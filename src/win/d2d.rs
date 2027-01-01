// src/win/d2d.rs
//
// Sub-system: the rendering floor. Direct2D draws the pixels, DirectWrite
// shapes and measures the text. Declared: the lowest this crate goes to put
// pixels on screen; below it sits D3D/DirectComposition, and only a [PAIN]
// justifies descending.
//
// Public API, in full - and the order it is called in (the pipeline lives
// in win/paint.rs):
//
//   new()                    once, before the window exists
//   layout(frame, w, h)      before draw(); device-independent
//   draw(hwnd, frame)        from WM_PAINT only
//   resize(D2D_SIZE_U)       from WM_SIZE, pixels
//   dpi()                    any time after new()
//   recreate(hwnd)           after device loss; paint::draw retries once
//
// Two resource lifetimes, and every field below belongs to one of them.
// (`Frame` is also defined here, because the renderer defines what a
// renderer can draw; win/paint.rs builds it from AppState.)
//
// Two resource lifetimes, and the module is organised around them:
//
// - Device-independent (the factories, the text format, every text layout):
//   created once, live for the process. A layout survives device loss —
//   which is why the object retained by `layout()` is the upgrade hook:
//   caret placement, selection rectangles, hit-testing and scroll math are
//   all queries against it (HitTestPoint, HitTestTextPosition,
//   HitTestTextRange, GetMetrics). See the tests at the bottom.
//
// - Device-dependent (the render target, its brushes): destroyed when the
//   GPU device is lost — a fullscreen mode switch, a driver reset, a remote
//   session change. Held in an Option and rebuilt on demand. Unlike GDI,
//   brushes are created once and reused across frames; the per-paint brush
//   was the GDI habit (former [PAIN] #7, `AutoBrush`), and it is wrong here.
//
// Coordinates are DIPs (1/96 inch), f32. The window hands us pixels
// (WM_SIZE, client rects); this module converts once, through the render
// target's DPI, and everything downstream is DIPs.

use windows::Win32::Foundation::{D2DERR_RECREATE_TARGET, HWND, RECT};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D_RECT_F, D2D_SIZE_U, D2D1_ALPHA_MODE_IGNORE, D2D1_COLOR_F, D2D1_PIXEL_FORMAT,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1_ANTIALIAS_MODE_ALIASED, D2D1_DRAW_TEXT_OPTIONS_NONE, D2D1_FACTORY_TYPE_SINGLE_THREADED,
    D2D1_HWND_RENDER_TARGET_PROPERTIES, D2D1_PRESENT_OPTIONS_NONE, D2D1_RENDER_TARGET_PROPERTIES,
    D2D1_RENDER_TARGET_TYPE_DEFAULT, D2D1_RENDER_TARGET_TYPE_SOFTWARE, D2D1_ROUNDED_RECT,
    D2D1CreateFactory, ID2D1Factory, ID2D1HwndRenderTarget, ID2D1SolidColorBrush,
};
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_FACTORY_TYPE_SHARED, DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_ITALIC,
    DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_WEIGHT_BOLD, DWRITE_FONT_WEIGHT_NORMAL,
    DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_HIT_TEST_METRICS, DWRITE_TEXT_METRICS, DWRITE_TEXT_RANGE,
    DWriteCreateFactory, IDWriteFactory, IDWriteTextFormat, IDWriteTextLayout,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Gdi::ValidateRect;
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::WindowsAndMessaging::GetClientRect;
use windows::core::{Result, w};
use windows_numerics::Vector2;

use crate::app::{self, Rgba, Theme};
mod table;

#[derive(Clone)]
enum RowLayout {
    Text(IDWriteTextLayout),
    Table(std::rc::Rc<table::Table>),
}
impl RowLayout {
    fn text(&self) -> Option<&IDWriteTextLayout> {
        match self {
            Self::Text(l) => Some(l),
            Self::Table(_) => None,
        }
    }
    fn height(&self) -> Result<f32> {
        match self {
            Self::Table(t) => Ok(t.height),
            Self::Text(l) => {
                let mut metrics = DWRITE_TEXT_METRICS::default();
                // SAFETY: live layout and local out-parameter.
                unsafe { l.GetMetrics(&mut metrics) }?;
                Ok(metrics.height)
            }
        }
    }
}

const MARGIN: f32 = 16.0;
/// Row indices at or above this, in the harness's rect query, mean
/// "the n-th button" (`BUTTON_BASE + n`) or "the n-th input"
/// (`INPUT_BASE + n`) rather than a Row.
const BUTTON_BASE: usize = usize::MAX / 2;
const INPUT_BASE: usize = usize::MAX / 2 + usize::MAX / 4;
/// The header strip's own pad, above and below its one line of text.
/// (The page margin is 16; the strip's is a little less, so the title
/// reads as part of the chrome, not as a block of the transcript.)
const HEADER_TOP: f32 = 10.0;
const HEADER_FONT_SIZE: f32 = 16.0;
const DOC_FONT_SIZE: f32 = 13.5;
/// The status strip at the bottom of the window, in DIPs.
const STATUS_HEIGHT: f32 = 24.0;
const STATUS_FONT_SIZE: f32 = 11.5;
/// The composer band between the transcript and the status strip, and
/// its text size, in DIPs. The band grows from this minimum.
const COMPOSER_HEIGHT: f32 = 52.0;
const COMPOSER_FONT_SIZE: f32 = 13.0;
/// The composer box's inset from its band, and the text's from the box.
const COMPOSER_PAD: f32 = 8.0;

// Colors used to be constants here (former [PAIN] #5). They are now the
// app's decision: `Frame` carries the resolved `Theme`, and the brushes
// are recolored per frame in `draw`. The conversion at the boundary keeps
// the app layer free of D2D types.

/// u8 RGBA, the app's currency, to f32 RGBA, D2D's.
/// A full-width band of the window between two y edges, in DIPs. The
/// header, the body, the status strip and its rule are all one of
/// these; "as wide as the window" is `frame_width`, never an infinite
/// edge ([PAIN] #52).
/// The modal card's padding, in DIPs.
const MODAL_PAD: f32 = 12.0;
/// The modal card's greatest width, in DIPs: a panel, even on a wide
/// window.
const MODAL_MAX_W: f32 = 560.0;

/// Which modal row a click at `x`, `y` (DIPs, client coordinates) is
/// on: the button or input whose rect contains the point - left and top
/// edges inclusive, right and bottom exclusive, so two buttons that
/// share a line have a gap that is nobody's. Text rows are not
/// clickable and never match. None when nothing does.
fn modal_hit(rows: &[FlatRow], x: f32, y: f32) -> Option<usize> {
    rows.iter().position(|r| {
        matches!(r.kind, RowKind::Button | RowKind::Input)
            && x >= r.rect.left
            && x < r.rect.right
            && y >= r.rect.top
            && y < r.rect.bottom
    })
}

/// The Row index of the n-th row matching `pred`, top to bottom.
fn nth_row(
    rows: &[app::layout::Row],
    n: usize,
    pred: impl Fn(&app::layout::Row) -> bool,
) -> Option<usize> {
    rows.iter()
        .enumerate()
        .filter(|(_, r)| pred(r))
        .nth(n)
        .map(|(i, _)| i)
}

/// Where the modal card goes: centred horizontally, inset by the page
/// margin, top at the body's top plus a margin - and never past the
/// body's bottom. A card taller than the body is clipped by the draw;
/// what fits is what shows.
pub(super) fn modal_card(
    content_h: f32,
    width: f32,
    composer_top: f32,
    header_h: f32,
) -> D2D_RECT_F {
    let card_w = (width - 2.0 * MARGIN).clamp(0.0, MODAL_MAX_W);
    let left = ((width - card_w) / 2.0).max(MARGIN);
    let top = header_h + MARGIN;
    let body_bottom = composer_top - MARGIN;
    let bottom = (top + content_h + 2.0 * MODAL_PAD).min(body_bottom);
    D2D_RECT_F {
        left,
        top,
        right: left + card_w,
        bottom: bottom.max(top),
    }
}

fn band(frame_width: f32, top: f32, bottom: f32) -> D2D_RECT_F {
    D2D_RECT_F {
        left: 0.0,
        top,
        right: frame_width,
        bottom,
    }
}

/// Where the composer box is drawn for a frame of this size, in DIPs:
/// inside its band, inset by the margin and the composer's own pad.
/// One function, so the draw and the click test cannot disagree.
fn composer_box(frame_width: f32, frame_height: f32, composer_top: f32) -> D2D_RECT_F {
    D2D_RECT_F {
        left: MARGIN,
        top: composer_top + COMPOSER_PAD,
        right: frame_width - MARGIN,
        bottom: frame_height - STATUS_HEIGHT - COMPOSER_PAD,
    }
}

fn color(c: Rgba) -> D2D1_COLOR_F {
    D2D1_COLOR_F {
        r: c.0 as f32 / 255.0,
        g: c.1 as f32 / 255.0,
        b: c.2 as f32 / 255.0,
        a: c.3 as f32 / 255.0,
    }
}

/// What one frame draws, copied out of the app state. Painting uses only
/// this, so it holds no reference into the state (the reentrancy rule).
pub(super) struct Frame {
    /// Wide string: DirectWrite layouts take UTF-16.
    header_text: Vec<u16>,
    /// The status bar's panes, left to right; each is its own layout.
    status: Vec<Vec<u16>>,
    /// The resolved palette for this frame - the app's color decision,
    /// carried across the boundary as owned data, never a reference.
    theme: Theme,
    /// The transcript's text scale, in basis points (10_000 = 100%).
    /// The floor rebuilds its text formats when this changes.
    font_scale: u16,
    /// The transcript, one entry per block: its frame and its rows.
    transcript: Vec<BlockFrame>,
    /// The selection's highlight, one UTF-16 range per text row it
    /// touches: `(block, row, from, to)`, from `app::selection::ranges`
    /// - the same walk the copy reads.
    selection: Vec<(usize, usize, u32, u32)>,
    /// The transcript's palette, resolved for the theme.
    palette: app::layout::Palette,
    /// How far the transcript is scrolled up, in DIPs (0 = the top).
    scroll_offset: f32,
    /// What the composer box shows: the draft, or the placeholder, or
    /// nothing when blurred (app::layout::composer_text).
    composer: Vec<u16>,
    /// Whether that text is a draft (drawn in the ink) or a placeholder
    /// (drawn faint).
    composer_is_draft: bool,
    /// Keep the insertion point even between blinks so scrolling stays put.
    composer_caret_utf16: u32,
    show_caret: bool,
    redirect_caret: Option<usize>,
    /// The open modal's rows, as the app lays them out. Empty when no
    /// modal is open.
    modal: Vec<app::layout::Row>,
    /// The keyboard cursor's row in the modal, if any.
    modal_sel: Option<usize>,
}

/// One block of the transcript as the floor draws it: a frame, then rows.
pub(super) struct BlockFrame {
    frame: app::layout::Frame,
    rows: Vec<app::layout::Row>,
}

impl Frame {
    /// A frame with no transcript, for the tests.
    #[cfg(test)]
    pub(super) fn chrome(header_text: &str, status: Vec<String>, theme: Theme) -> Frame {
        Frame {
            header_text: header_text.encode_utf16().collect(),
            status: status.iter().map(|p| p.encode_utf16().collect()).collect(),
            theme,
            font_scale: app::FontScale::BASE.basis_points(),
            transcript: Vec::new(),
            selection: Vec::new(),
            palette: *app::layout::palette_for(&theme),
            scroll_offset: 0.0,
            composer: Vec::new(),
            composer_is_draft: false,
            composer_caret_utf16: 0,
            show_caret: false,
            redirect_caret: None,
            modal: Vec::new(),
            modal_sel: None,
        }
    }
}

/// Snapshots the state. Called inside a short borrow; borrows nothing.
pub(super) fn frame(state: &app::AppState) -> Frame {
    Frame {
        header_text: app::header_text(state).encode_utf16().collect(),
        status: app::status_text(state)
            .iter()
            .map(|p| p.encode_utf16().collect())
            .collect(),
        theme: state.theme,
        font_scale: state.font_scale.basis_points(),
        transcript: app::layout::blocks(state)
            .into_iter()
            .map(|(frame, rows)| BlockFrame { frame, rows })
            .collect(),
        selection: state
            .selection
            .as_ref()
            .map(|sel| {
                let rows: Vec<Vec<app::layout::Row>> = app::layout::blocks(state)
                    .into_iter()
                    .map(|(_, rows)| rows)
                    .collect();
                app::selection::ranges(&rows, sel)
                    .into_iter()
                    .map(|(b, r, a, z)| (b, r, a as u32, z as u32))
                    .collect()
            })
            .unwrap_or_default(),
        palette: *app::layout::palette_for(&state.theme),
        scroll_offset: state.scroll.resolved(),
        composer: app::layout::composer_text(state).encode_utf16().collect(),
        composer_is_draft: !state.composer.text.is_empty(),
        composer_caret_utf16: state.composer.text
            [..state.composer.caret.min(state.composer.text.len())]
            .encode_utf16()
            .count() as u32,
        show_caret: state.composer.focused
            && state.caret_visible
            && state.open_modal == app::agent::ModalId::None
            && state.redirect_focus.is_none(),
        redirect_caret: state
            .redirect_focus
            .filter(|_| state.caret_visible && state.open_modal == app::agent::ModalId::None),
        modal: app::layout::modal_rows(state).1,
        modal_sel: state.modal_sel,
    }
}

/// The rendering floor: what the window is drawn with.
///
/// Create once in `new()`, keep for the window's life.
pub(super) struct D2dRenderer {
    // Device-independent: these live forever.
    d2d: ID2D1Factory,
    dwrite: IDWriteFactory,
    text_format: IDWriteTextFormat,
    #[allow(
        dead_code,
        reason = "the transcript's format; drawn by the chat renderer"
    )]
    doc_format: IDWriteTextFormat,
    status_format: IDWriteTextFormat,
    // Device-dependent: dies with the GPU device, rebuilt on demand.
    target: Option<Target>,
    /// The laid-out text of the last frame. Device-independent, so it
    /// survives target recreation. The upgrade surface for an app: queries
    /// against this object are how a caret or a selection gets built.
    layout: Option<IDWriteTextLayout>,
    /// The status bar's panes, one layout each, in draw order.
    status_layouts: Vec<IDWriteTextLayout>,
    /// The composer's text, and its format (a size of its own).
    composer_layout: Option<IDWriteTextLayout>,
    composer_format: IDWriteTextFormat,
    mono_format: IDWriteTextFormat,
    /// The scale the four text formats were built at, in basis points.
    /// A `Frame` at a different scale rebuilds them all - the sizes are
    /// the design sizes times the scale.
    formats_scale: u16,
    /// One layout per text or table row of the transcript, in order, and
    /// where every row was placed. Both rebuilt by every `layout()`.
    row_layouts: Vec<RowLayout>,
    /// What each `row_layouts[i]` was built from - the row, the
    /// width, and the height it measured. A paint that changed neither
    /// the row nor the width reuses the layout AND the height - which
    /// is every row but the streaming one, on every keystroke and
    /// scroll tick ([PAIN] #62). Parallel to `row_layouts`.
    row_cache: Vec<(app::layout::Row, f32, f32)>,
    /// The frames behind framed blocks, in draw order (behind the rows).
    frame_rects: Vec<FrameRect>,
    /// Every row of the transcript with its rect, in row order, so
    /// draw() only iterates.
    flat: Vec<FlatRow>,
    /// The modal's rows, laid out and placed - the same shape as the
    /// transcript's - and the card they sit on. Empty when none is open.
    /// `modal_rows` is the list they were built from, kept so a click
    /// resolves to the action that was DRAWN, not to whatever the app's
    /// state says now.
    modal_flat: Vec<FlatRow>,
    modal_text: Vec<RowLayout>,
    modal_card: Option<D2D_RECT_F>,
    modal_rows: Vec<app::layout::Row>,
    /// The transcript's rows as last laid out, block by block, so a
    /// click resolves to the action that was DRAWN - the modal's rule.
    transcript_rows: Vec<app::layout::Row>,
    /// The same rows, still one list per block - what a by-LABEL button
    /// lookup walks (`app::button_row_with_label`), since the flat list
    /// has lost the block boundaries.
    transcript_blocks: Vec<(app::layout::Frame, Vec<app::layout::Row>)>,
    /// The composer box as last drawn, so a click can be asked whether
    /// it is inside it. `None` before the first layout.
    composer_rect: Option<D2D_RECT_F>,
    /// The header font's line height, measured by DirectWrite once at
    /// `new()` from a one-line layout: the header strip is twice its pad
    /// plus this, so the strip is exactly as tall as its text needs.
    header_line_h: f32,
    /// The transcript's scroll offset as last laid out, in DIPs: the
    /// click test undoes it to find the row that was drawn.
    scroll_offset: f32,
    /// The transcript's total height, in DIPs.
    content_height: f32,
    /// Shared boundary for transcript, modal and input hit testing.
    composer_top: f32,
    composer_scroll: f32,
    caret_rect: D2D_RECT_F,
}

/// One row of the transcript, flattened for drawing.
struct FlatRow {
    /// Where the row goes, in DIPs from the transcript's top.
    rect: D2D_RECT_F,
    /// The text layout, for a `Row::Text`; the index into `row_layouts`.
    text: Option<usize>,
    style: app::layout::Style,
    kind: RowKind,
    /// A button's label or an input's draft, laid out - built in
    /// `layout_rows`, never inside the draw ([PAIN] #35).
    label: Option<IDWriteTextLayout>,
    /// Draft end in layout coordinates, retained between blinks for scrolling.
    input_end: Option<(Vector2, bool)>,
    /// The modal's keyboard selection.
    selected: bool,
    /// The transcript selection's ranges in THIS row, in UTF-16
    /// offsets into its text - painted behind the ink. Empty unless
    /// the row is text and the selection touches it.
    selected_ranges: Vec<(u32, u32)>,
    /// Which `Row` this flat line came from - an index into the
    /// transcript's (or modal's) rows as laid out. A wrapped text row
    /// spans several flat lines, all with the same index.
    row: usize,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum RowKind {
    Text,
    Button,
    Input,
}

/// A frame behind a block: its fill, and where.
struct FrameRect {
    fill: app::layout::Frame,
    rect: D2D_RECT_F,
}

// Brushes are created from the target and die with it.
/// The renderer's per-frame vectors, taken out for the draw so that
/// `&mut Target` can coexist with reading them (see `draw`).
struct Taken {
    flat: Vec<FlatRow>,
    row_layouts: Vec<RowLayout>,
    row_cache: Vec<(app::layout::Row, f32, f32)>,
    frame_rects: Vec<FrameRect>,
    status_layouts: Vec<IDWriteTextLayout>,
    composer_layout: Option<IDWriteTextLayout>,
    modal_flat: Vec<FlatRow>,
    modal_text: Vec<RowLayout>,
    modal_card: Option<D2D_RECT_F>,
    modal_rows: Vec<app::layout::Row>,
}

struct Target {
    rt: ID2D1HwndRenderTarget,
    header: ID2D1SolidColorBrush,
    body: ID2D1SolidColorBrush,
    marker: ID2D1SolidColorBrush,
    ink: ID2D1SolidColorBrush,
    /// The document's text. A brush of its own rather than a recolored
    /// `ink`, so nothing between BeginDraw and EndDraw has to CREATE
    /// anything ([PAIN] #35) - and so the document and the chrome can
    /// differ in colour under one theme.
    doc_ink: ID2D1SolidColorBrush,
    /// The transcript's ink, recolored per style within a frame.
    row_ink: ID2D1SolidColorBrush,
    /// A frame fill or a button/input border, recolored per use.
    fill: ID2D1SolidColorBrush,
}

impl D2dRenderer {
    /// Creates the device-independent half. No window involved.
    pub(super) fn new() -> Result<Self> {
        // SAFETY: plain COM factory calls; the generic picks the type.
        let d2d =
            unsafe { D2D1CreateFactory::<ID2D1Factory>(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)? };
        // SAFETY: plain COM factory call; the generic picks the type.
        let dwrite = unsafe { DWriteCreateFactory::<IDWriteFactory>(DWRITE_FACTORY_TYPE_SHARED)? };
        let text_format = make_text_format(&dwrite, HEADER_FONT_SIZE)?;
        let doc_format = make_text_format(&dwrite, DOC_FONT_SIZE)?;
        let status_format = make_text_format(&dwrite, STATUS_FONT_SIZE)?;
        let composer_format = make_text_format(&dwrite, COMPOSER_FONT_SIZE)?;
        let mono_format = make_mono_format(&dwrite, DOC_FONT_SIZE - 1.0)?;
        // The header's line height, from a real layout of the real format:
        // the strip's height is derived from it, not guessed.
        // SAFETY: plain DWrite call; the factory and format are live.
        let probe = unsafe {
            dwrite.CreateTextLayout(&[b'M' as u16; 4], &text_format, f32::MAX, f32::MAX)?
        };
        let mut m = DWRITE_TEXT_METRICS::default();
        // SAFETY: out-pointer to an initialized local; probe is live.
        unsafe { probe.GetMetrics(&mut m) }?;
        let header_line_h = m.height;
        Ok(Self {
            d2d,
            dwrite,
            text_format,
            doc_format,
            status_format,
            composer_layout: None,
            target: None,
            layout: None,
            status_layouts: Vec::new(),
            row_layouts: Vec::new(),
            row_cache: Vec::new(),
            frame_rects: Vec::new(),
            flat: Vec::new(),
            modal_flat: Vec::new(),
            modal_text: Vec::new(),
            modal_card: None,
            modal_rows: Vec::new(),
            transcript_rows: Vec::new(),
            transcript_blocks: Vec::new(),
            composer_rect: None,
            header_line_h,
            scroll_offset: 0.0,
            content_height: 0.0,
            composer_top: 0.0,
            composer_scroll: 0.0,
            caret_rect: D2D_RECT_F::default(),
            composer_format,
            mono_format,
            formats_scale: app::FontScale::BASE.basis_points(),
        })
    }

    /// DIPs per inch. With a target, the target's. Without one - which
    /// is the case on the FIRST frame, because `layout` runs before `draw`
    /// creates the target - the WINDOW's, from `GetDpiForWindow`.
    ///
    /// [PAIN] #39: this used to return (96, 96) when there was no target,
    /// i.e. "the system default" - which on a scaled monitor is wrong by
    /// the scale factor. The first frame laid out at 96 DPI and drew at
    /// 120, so text was wrong-sized for one paint and snapped on the
    /// next. Invisible in a screenshot taken after the second paint; very
    /// visible as a flicker on a 150% or 200% display.
    pub(super) fn dpi(&self, hwnd: HWND) -> (f32, f32) {
        match &self.target {
            Some(t) => {
                let (mut x, mut y) = (0.0f32, 0.0f32);
                // SAFETY: out-pointers to initialized locals.
                unsafe { t.rt.GetDpi(&mut x, &mut y) };
                (x, y)
            }
            None => {
                // SAFETY: plain Win32 call. Returns 0 for a null or
                // invalid hwnd - NOT 96 - and 0 would be a division by
                // zero downstream, so 0 falls back to 96.
                let dpi = unsafe { GetDpiForWindow(hwnd) };
                let dpi = if dpi == 0 { 96 } else { dpi };
                (dpi as f32, dpi as f32)
            }
        }
    }

    /// (Re)creates the device-dependent half for `hwnd` at `pixels` size.
    fn create_target(&mut self, hwnd: HWND, pixels: D2D_SIZE_U) -> Result<()> {
        // The app's decision (a user never sets it; the harness always
        // does): software rasterises on the CPU with the same Direct2D -
        // no GPU target created and destroyed dozens of times per run.
        let r#type = if app::software_rendering() {
            D2D1_RENDER_TARGET_TYPE_SOFTWARE
        } else {
            D2D1_RENDER_TARGET_TYPE_DEFAULT
        };
        let props = D2D1_RENDER_TARGET_PROPERTIES {
            r#type,
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                alphaMode: D2D1_ALPHA_MODE_IGNORE, // the window is opaque
            },
            // 0.0 adopts the system DPI; the target owns DIP<->pixel after.
            dpiX: 0.0,
            dpiY: 0.0,
            usage: Default::default(),
            minLevel: Default::default(),
        };
        let hwnd_props = D2D1_HWND_RENDER_TARGET_PROPERTIES {
            hwnd,
            pixelSize: pixels,
            presentOptions: D2D1_PRESENT_OPTIONS_NONE,
        };
        // SAFETY: plain D2D call; hwnd live, props initialized.
        let rt = unsafe { self.d2d.CreateHwndRenderTarget(&props, &hwnd_props)? };
        let brush = |c: D2D1_COLOR_F| -> Result<ID2D1SolidColorBrush> {
            // SAFETY: rt is live; None properties means defaults.
            unsafe { rt.CreateSolidColorBrush(&c, None) }
        };
        // Neutral seed colors; draw() recolors from the frame's theme
        // before anything is drawn, so what is set here is never seen.
        let neutral = D2D1_COLOR_F {
            r: 0.5,
            g: 0.5,
            b: 0.5,
            a: 1.0,
        };
        self.target = Some(Target {
            header: brush(neutral)?,
            body: brush(neutral)?,
            marker: brush(neutral)?,
            ink: brush(neutral)?,
            doc_ink: brush(neutral)?,
            row_ink: brush(neutral)?,
            fill: brush(neutral)?,
            rt,
        });
        Ok(())
    }

    /// The window's DPI changed (WM_DPICHANGED). The target was created
    /// at the old DPI and D2D does not re-read it for an HWND target, so
    /// it is dropped here and rebuilt at the new one on the next paint -
    /// the same recovery as device loss, for the same reason: everything
    /// device-dependent is derived from a fact that just changed.
    pub(super) fn dpi_changed(&mut self) {
        self.target = None;
    }

    /// Sizes the render target in pixels. Called from WM_SIZE.
    pub(super) fn resize(&mut self, pixels: D2D_SIZE_U) -> Result<()> {
        if let Some(t) = &self.target {
            // SAFETY: plain D2D call on a live target.
            unsafe { t.rt.Resize(&pixels)? };
        }
        Ok(())
    }

    /// Lays out the frame's text. Device-independent: runs before any
    /// target exists and survives its loss. Retained until the next call;
    /// queries against it are the upgrade surface (see the tests).
    pub(super) fn layout(&mut self, frame: &Frame, width_dip: f32, height_dip: f32) -> Result<()> {
        self.scroll_offset = frame.scroll_offset;
        // A different zoom rebuilds the text formats first: every layout
        // below is shaped by them. Formats are device-independent, so
        // they are rebuilt here, not on target recreation.
        if self.formats_scale != frame.font_scale {
            let k = f32::from(frame.font_scale) / 10_000.0;
            self.text_format = make_text_format(&self.dwrite, HEADER_FONT_SIZE * k)?;
            self.doc_format = make_text_format(&self.dwrite, DOC_FONT_SIZE * k)?;
            self.status_format = make_text_format(&self.dwrite, STATUS_FONT_SIZE * k)?;
            self.composer_format = make_text_format(&self.dwrite, COMPOSER_FONT_SIZE * k)?;
            self.mono_format = make_mono_format(&self.dwrite, (DOC_FONT_SIZE - 1.0) * k)?;
            self.formats_scale = frame.font_scale;
            // Every cached layout was shaped by the OLD formats: a zoom
            // rebuilds all of them, whatever the rows say ([PAIN] #62).
            self.row_cache.clear();
            self.row_layouts.clear();
        }
        let text_w = (width_dip - 2.0 * MARGIN).max(0.0);
        // SAFETY: plain DWrite calls; factories and formats are live.
        unsafe {
            let header_h = self.header_line_h;
            self.layout = Some(self.dwrite.CreateTextLayout(
                &frame.header_text,
                &self.text_format,
                text_w,
                header_h,
            )?);
            // The status panes: one layout each, no wrapping, the strip's
            // height. (They are short by construction - app::status_text.)
            self.status_layouts = frame
                .status
                .iter()
                .map(|pane| {
                    self.dwrite.CreateTextLayout(
                        pane,
                        &self.status_format,
                        width_dip.max(0.0),
                        STATUS_HEIGHT,
                    )
                })
                .collect::<Result<Vec<_>>>()?;
        }
        // SAFETY: plain DWrite call; the factory and format are live.
        unsafe {
            let composer_w = (width_dip - 2.0 * MARGIN - 2.0 * COMPOSER_PAD).max(0.0);
            let layout = self.dwrite.CreateTextLayout(
                &frame.composer,
                &self.composer_format,
                composer_w,
                f32::MAX,
            )?;
            let mut text = DWRITE_TEXT_METRICS::default();
            layout.GetMetrics(&mut text)?;
            let mut hit = DWRITE_HIT_TEST_METRICS::default();
            let (mut x, mut y) = (0.0, 0.0);
            layout.HitTestTextPosition(
                frame.composer_caret_utf16,
                false,
                &mut x,
                &mut y,
                &mut hit,
            )?;
            let line = hit.height.max(COMPOSER_FONT_SIZE);
            let limit = (height_dip / 3.0).clamp(COMPOSER_HEIGHT, 192.0);
            let content = text.height.max(y + line);
            let height = if frame.composer_is_draft {
                (content.ceil() + 4.0 * COMPOSER_PAD).clamp(COMPOSER_HEIGHT, limit)
            } else {
                COMPOSER_HEIGHT
            };
            self.composer_top = height_dip - STATUS_HEIGHT - height;
            let rect = composer_box(width_dip, height_dip, self.composer_top);
            let visible = height - 4.0 * COMPOSER_PAD;
            // Follow the insertion line in both directions, also after resize/deletion.
            self.composer_scroll = self
                .composer_scroll
                .max(y + line - visible)
                .min(y)
                .min((content - visible).max(0.0));
            let left = rect.left + COMPOSER_PAD + x;
            let top = rect.top + COMPOSER_PAD + y - self.composer_scroll;
            self.caret_rect = D2D_RECT_F {
                left,
                top,
                right: left + 1.5,
                bottom: top + line,
            };
            self.composer_rect = Some(rect);
            self.composer_layout = Some(layout);
        }
        self.layout_rows(frame, width_dip)?;
        self.layout_modal(frame, width_dip)
    }

    /// Lays the open modal out: one layout per row, `place()` on a
    /// single unframed block (the card is the frame, drawn by `draw`),
    /// then the card - a pure function of the content's size and the
    /// body. Empty when no modal is open.
    fn layout_modal(&mut self, frame: &Frame, width_dip: f32) -> Result<()> {
        self.modal_flat.clear();
        self.modal_text.clear();
        self.modal_card = None;
        self.modal_rows = frame.modal.clone();
        if frame.modal.is_empty() {
            return Ok(());
        }
        let m = app::layout::Metrics::default();
        let card_w = (width_dip - 2.0 * MARGIN).clamp(0.0, MODAL_MAX_W);
        let text_w = (card_w - 2.0 * MODAL_PAD).max(0.0);
        // SAFETY: plain DWrite calls; the factory and formats are live.
        unsafe {
            for row in &frame.modal {
                let (text, max_w, max_h) = match row {
                    app::layout::Row::Table { align, rows, .. } => {
                        self.modal_text.push(RowLayout::Table(
                            table::Table::build(
                                &self.dwrite,
                                &self.doc_format,
                                align,
                                rows,
                                text_w,
                            )?
                            .into(),
                        ));
                        continue;
                    }
                    app::layout::Row::Text(t, _) | app::layout::Row::RichText { text: t, .. } => {
                        (t.clone(), text_w, f32::MAX)
                    }
                    app::layout::Row::Button { label, .. } => (label.clone(), f32::MAX, m.button_h),
                    // An empty input shows its hint, in the faint ink
                    // (its style, set in layout_modal, says so).
                    app::layout::Row::Input { draft, hint, .. } => {
                        let shown = if draft.is_empty() { hint } else { draft };
                        (shown.clone(), f32::MAX, m.input_h)
                    }
                };
                self.modal_text
                    .push(RowLayout::Text(self.dwrite.CreateTextLayout(
                        &text.encode_utf16().collect::<Vec<_>>(),
                        &self.doc_format,
                        max_w,
                        max_h,
                    )?));
            }
        }
        let heights = self
            .modal_text
            .iter()
            .map(RowLayout::height)
            .collect::<Result<Vec<_>>>()?;
        let rows: Vec<app::layout::Row> = frame.modal.clone();
        let (placed, content_h) =
            app::layout::place(&[(app::layout::Frame::None, rows.clone())], &heights, &m);
        let placed = placed.into_iter().next().unwrap_or_default();
        let card = modal_card(
            content_h,
            width_dip,
            self.composer_top,
            self.header_height(),
        );
        self.modal_card = Some(card);
        let left = card.left + MODAL_PAD;
        // A panel taller than the card keeps its trailing buttons in
        // view: the content that overflows is the text, and the card's
        // clip hides it; the buttons - Close, always - are shifted up so
        // their last line sits flush with the card's bottom. The trailing
        // run is the buttons at the END of the row list, contiguous.
        let over = (card.top + MODAL_PAD + content_h + MODAL_PAD - card.bottom).max(0.0);
        let trailing_from = rows
            .iter()
            .rposition(|r| {
                matches!(
                    r,
                    app::layout::Row::Text(..)
                        | app::layout::Row::RichText { .. }
                        | app::layout::Row::Table { .. }
                )
            })
            .map(|i| i + 1)
            .unwrap_or(0);
        // The buttons keep their place relative to each other; the whole
        // run moves up by the overflow, so its last line ends flush with
        // the card's bottom.
        let shift = if trailing_from < rows.len() {
            over
        } else {
            0.0
        };
        let mut btn_x = left;
        let mut btn_top = f32::MIN;
        for (ti, (row, p)) in rows.iter().zip(&placed).enumerate() {
            if p.top != btn_top {
                btn_x = left;
                btn_top = p.top;
            }
            let lift = if ti >= trailing_from { shift } else { 0.0 };
            let top = card.top + MODAL_PAD + p.top - lift;
            let (kind, style, text) = match row {
                app::layout::Row::Table { .. } => {
                    (RowKind::Text, app::layout::Style::Response, Some(ti))
                }
                app::layout::Row::Text(_, style) | app::layout::Row::RichText { style, .. } => {
                    (RowKind::Text, *style, Some(ti))
                }
                // An empty input shows its hint in the faint ink; with a
                // draft, the button's ink (the modal's input is a filter).
                app::layout::Row::Input { draft, .. } => (
                    RowKind::Input,
                    if draft.is_empty() {
                        app::layout::Style::Note
                    } else {
                        app::layout::Style::Button
                    },
                    None,
                ),
                app::layout::Row::Button { .. } => {
                    (RowKind::Button, app::layout::Style::Button, None)
                }
            };
            let is_text = matches!(
                row,
                app::layout::Row::Text(_, _)
                    | app::layout::Row::RichText { .. }
                    | app::layout::Row::Table { .. }
            );
            let is_input = matches!(row, app::layout::Row::Input { .. });
            let r = if is_text {
                D2D_RECT_F {
                    left,
                    top,
                    right: left + text_w,
                    bottom: top + p.height,
                }
            } else if is_input {
                D2D_RECT_F {
                    left,
                    top,
                    right: left + text_w,
                    bottom: top + m.input_h,
                }
            } else {
                let w = label_width(self.modal_text.get(ti).and_then(RowLayout::text))?
                    + 2.0 * m.padding;
                let r = D2D_RECT_F {
                    left: btn_x,
                    top,
                    right: btn_x + w,
                    bottom: top + m.button_h,
                };
                btn_x = r.right + m.row_gap;
                r
            };
            let kind = if is_input { RowKind::Input } else { kind };
            self.modal_flat.push(FlatRow {
                rect: r,
                kind,
                style,
                text,
                input_end: None,
                selected: frame.modal_sel == Some(ti),
                selected_ranges: Vec::new(),
                label: if is_text {
                    None
                } else {
                    self.modal_text.get(ti).and_then(RowLayout::text).cloned()
                },
                row: ti,
            });
        }
        Ok(())
    }

    /// Builds one layout per text row, measures them, positions every
    /// row and every frame. The measure is the only reason this is not
    /// in `app`; everything that follows it is arithmetic on the result.
    fn layout_rows(&mut self, frame: &Frame, width_dip: f32) -> Result<()> {
        // Kept beside the flat rows, which are built from it below, in
        // the same order - so flat index i is row i.
        self.transcript_rows = frame
            .transcript
            .iter()
            .flat_map(|b| b.rows.iter().cloned())
            .collect();
        let m = app::layout::Metrics::default();
        let col_left = MARGIN;
        let col_right = (width_dip - MARGIN).max(col_left);
        let text_w = (col_right - col_left - 2.0 * m.padding).max(0.0);
        // Each text row, in flat order, wants (row, width, mono). A
        // row whose content AND width equal what its index was last
        // built from reuses that layout - every row but the streaming
        // one, on every keystroke and scroll tick ([PAIN] #62). The
        // formats are the third key, and a zoom rebuilds them above.
        let wanted: Vec<(app::layout::Row, f32, bool)> = frame
            .transcript
            .iter()
            .flat_map(|b| b.rows.iter().map(move |r| (b.frame, r)))
            .filter_map(|(frame, r)| match r {
                app::layout::Row::Table { .. } => Some((
                    r.clone(),
                    if frame == app::layout::Frame::None {
                        col_right - col_left
                    } else {
                        text_w
                    },
                    false,
                )),
                app::layout::Row::Text(_, style) => {
                    let mono = matches!(
                        style,
                        app::layout::Style::CodeBlock | app::layout::Style::Output
                    );
                    let w = if matches!(style, app::layout::Style::CodeBlock) {
                        (text_w - 2.0 * m.padding).max(0.0)
                    } else {
                        text_w
                    };
                    Some((r.clone(), w, mono))
                }
                app::layout::Row::RichText { style, .. } => {
                    let w = if matches!(style, app::layout::Style::Quote) {
                        (text_w - 14.0).max(0.0)
                    } else {
                        text_w
                    };
                    Some((r.clone(), w, false))
                }
                _ => None,
            })
            .collect();
        let old_cache = std::mem::take(&mut self.row_cache);
        let old_layouts = std::mem::take(&mut self.row_layouts);
        let mut cache = Vec::with_capacity(wanted.len());
        let mut heights = Vec::with_capacity(wanted.len());
        self.row_layouts = wanted
            .into_iter()
            .enumerate()
            .map(|(i, (row, w, mono))| -> Result<RowLayout> {
                let style = match &row {
                    app::layout::Row::Table { .. } => app::layout::Style::Response,
                    app::layout::Row::Text(_, st)
                    | app::layout::Row::RichText { style: st, .. } => *st,
                    _ => unreachable!("only text rows are wanted"),
                };
                if let Some((r, cw, ch)) = old_cache.get(i)
                    && *r == row
                    && *cw == w
                    && let Some(l) = old_layouts.get(i)
                {
                    cache.push((row, w, *ch));
                    heights.push(*ch);
                    return Ok(l.clone());
                }
                let fmt = if mono {
                    &self.mono_format
                } else {
                    &self.doc_format
                };
                let l = match &row {
                    app::layout::Row::Table { align, rows, .. } => RowLayout::Table(
                        table::Table::build(&self.dwrite, fmt, align, rows, w)?.into(),
                    ),
                    app::layout::Row::Text(t, style) => {
                        RowLayout::Text(build_styled_layout(&self.dwrite, fmt, t, &[], *style, w)?)
                    }
                    app::layout::Row::RichText { text, spans, style } => RowLayout::Text(
                        build_styled_layout(&self.dwrite, fmt, text, spans, *style, w)?,
                    ),
                    _ => unreachable!("only text rows are wanted"),
                };
                let h = match style {
                    app::layout::Style::Rule => 10.0,
                    app::layout::Style::CodeBlock => l.height()? + 2.0 * m.padding,
                    _ => l.height()?,
                };
                cache.push((row, w, h));
                heights.push(h);
                Ok(l)
            })
            .collect::<Result<Vec<_>>>()?;
        self.row_cache = cache;
        let blocks: Vec<(app::layout::Frame, Vec<app::layout::Row>)> = frame
            .transcript
            .iter()
            .map(|b| (b.frame, b.rows.clone()))
            .collect();
        let (placed, total) = app::layout::place(&blocks, &heights, &m);
        self.content_height = total;

        self.frame_rects.clear();
        self.flat.clear();
        let mut ti = 0usize;
        let mut row_i = 0usize;
        for ((frame_kind, rows), placement) in blocks.iter().zip(&placed) {
            let framed = *frame_kind != app::layout::Frame::None;
            if framed && let (Some(first), Some(last)) = (placement.first(), placement.last()) {
                self.frame_rects.push(FrameRect {
                    fill: *frame_kind,
                    rect: D2D_RECT_F {
                        left: col_left,
                        top: first.top - m.padding,
                        right: col_right,
                        bottom: last.top + last.height + m.padding,
                    },
                });
            }
            let inner_left = if framed {
                col_left + m.padding
            } else {
                col_left
            };
            let inner_right = if framed {
                col_right - m.padding
            } else {
                col_right
            };
            // Buttons run left to right on one line, each on its own
            // Placed; a row of buttons shares a top.
            let mut btn_x = inner_left;
            let mut btn_top = f32::MIN;
            for (row, p) in rows.iter().zip(placement) {
                if p.top != btn_top {
                    btn_x = inner_left;
                    btn_top = p.top;
                }
                let mut input_end = None;
                let (kind, style, label, text) = match row {
                    app::layout::Row::Table { .. } => {
                        (RowKind::Text, app::layout::Style::Response, None, Some(ti))
                    }
                    app::layout::Row::Text(_, style) | app::layout::Row::RichText { style, .. } => {
                        (RowKind::Text, *style, None, Some(ti))
                    }
                    // One line, never wrapping: the width is the layout's.
                    app::layout::Row::Button { label, .. } => (
                        RowKind::Button,
                        app::layout::Style::Button,
                        Some(unsafe {
                            // SAFETY: plain DWrite call; factory and format are live.
                            self.dwrite.CreateTextLayout(
                                &label.encode_utf16().collect::<Vec<_>>(),
                                &self.doc_format,
                                f32::MAX,
                                m.button_h,
                            )?
                        }),
                        None,
                    ),
                    app::layout::Row::Input {
                        draft,
                        hint,
                        action,
                    } => (
                        RowKind::Input,
                        // The hint is the faint ink; the draft, the output's.
                        if draft.is_empty() {
                            app::layout::Style::Note
                        } else {
                            app::layout::Style::Output
                        },
                        Some(unsafe {
                            // SAFETY: plain DWrite call; factory and format are live.
                            let shown = if draft.is_empty() { hint } else { draft };
                            let shown: Vec<_> = shown.encode_utf16().collect();
                            let layout = self.dwrite.CreateTextLayout(
                                &shown,
                                &self.doc_format,
                                (inner_right - inner_left - 2.0 * m.padding).max(0.0),
                                f32::MAX,
                            )?;
                            let pos = if draft.is_empty() {
                                0
                            } else {
                                shown.len() as u32
                            };
                            let (mut x, mut y) = (0.0, 0.0);
                            let mut hit = DWRITE_HIT_TEST_METRICS::default();
                            layout.HitTestTextPosition(pos, false, &mut x, &mut y, &mut hit)?;
                            let visible = matches!(action, app::layout::Action::FocusRedirect(i) if Some(*i) == frame.redirect_caret);
                            input_end = Some((Vector2 { x, y }, visible));
                            layout
                        }),
                        None,
                    ),
                };
                let rect = match kind {
                    RowKind::Text => D2D_RECT_F {
                        left: inner_left,
                        top: p.top,
                        right: inner_right,
                        bottom: p.top + p.height,
                    },
                    RowKind::Button => {
                        let w = label_width(label.as_ref())? + 2.0 * m.padding;
                        let r = D2D_RECT_F {
                            left: btn_x,
                            top: p.top,
                            right: (btn_x + w).min(inner_right),
                            bottom: p.top + p.height,
                        };
                        btn_x += w + 6.0;
                        r
                    }
                    RowKind::Input => D2D_RECT_F {
                        left: inner_left,
                        top: p.top,
                        right: inner_right,
                        bottom: p.top + p.height,
                    },
                };
                if text.is_some() {
                    ti += 1;
                }
                self.flat.push(FlatRow {
                    rect,
                    text,
                    style,
                    kind,
                    label,
                    input_end,
                    selected: false,
                    selected_ranges: Vec::new(),
                    row: row_i,
                });
                row_i += 1;
            }
        }
        // The selection, onto the rows it touches: `frame.selection`
        // names (block, row-in-block); the flat rows are one list, so
        // the block's offset is added - the same arithmetic as
        // `text_row_rect_px` ([PAIN] #60).
        let mut offset = 0usize;
        for (b, (_, rows)) in blocks.iter().enumerate() {
            for &(sb, sr, a, z) in &frame.selection {
                if sb == b
                    && let Some(flat) = self.flat.get_mut(offset + sr)
                {
                    flat.selected_ranges.push((a, z));
                }
            }
            let _ = rows.len();
            offset += rows.len();
        }
        self.transcript_blocks = blocks;
        Ok(())
    }

    /// The flat line that drew the transcript's `Row` `row_i` - the
    /// first of them, for a wrapped text row. `None` if there is no
    /// such row. The harness aims a click by Row, which is the index
    /// the app's own row list uses.
    pub(super) fn flat_of_row(&self, row_i: usize) -> Option<usize> {
        self.flat.iter().position(|f| f.row == row_i)
    }

    /// Presents one frame. Call only from WM_PAINT.
    ///
    /// Every fallible call runs before BeginDraw: once drawing starts, the
    /// frame must reach ValidateRect and EndDraw — an early return between
    /// them leaves the update region unvalidated and WM_PAINT repeats
    /// forever. ([PAIN] #12, the D2D edition of the GDI trap: GDI's
    /// BeginPaint/EndPaint validated for you; Draw does not.)
    ///
    /// On `D2DERR_RECREATE_TARGET` the device-dependent half is dropped and
    /// the error returned; the caller (win/paint.rs) rebuilds via
    /// [`Self::recreate`] and retries once. The retained layout
    /// ([`Self::layout`]) is device-independent and survives all of this.
    pub(super) fn draw(&mut self, hwnd: HWND, frame: &Frame) -> Result<()> {
        let Some(pixels) = client_px(hwnd)? else {
            return Ok(());
        };
        if self.target.is_none() {
            self.create_target(hwnd, pixels)?;
        }
        // Both are established above or by layout(): if either is
        // somehow missing, the honest answer is "nothing drawn", not a
        // panic on the UI thread. (The lint does not allow unwrap here,
        // and it is right: a panic in WndProc takes the process down.)
        // The frame is taken out of the renderer for the draw: the rows
        // need `&mut Target` (brush colors change per row), and a frame
        // borrowed from `self` would conflict with it. Owned data, put
        // back before returning.
        let Some(layout) = self.layout.take() else {
            return Ok(());
        };

        // Rows and layouts for the draw, taken out so `target` (a
        // mutable borrow of self) can coexist with reading them.
        // Read before `target` borrows self mutably below.
        let header_h = self.header_height();
        let composer_top = self.composer_top;
        let composer_scroll = self.composer_scroll;
        let caret_rect = frame.show_caret.then_some(self.caret_rect);
        let taken = Taken {
            flat: std::mem::take(&mut self.flat),
            row_layouts: std::mem::take(&mut self.row_layouts),
            row_cache: std::mem::take(&mut self.row_cache),
            frame_rects: std::mem::take(&mut self.frame_rects),
            status_layouts: std::mem::take(&mut self.status_layouts),
            composer_layout: self.composer_layout.take(),
            modal_flat: std::mem::take(&mut self.modal_flat),
            modal_text: std::mem::take(&mut self.modal_text),
            modal_card: self.modal_card.take(),
            modal_rows: std::mem::take(&mut self.modal_rows),
        };
        let scale = 96.0 / self.dpi(hwnd).0;
        let Some(target) = self.target.as_mut() else {
            self.layout = Some(layout);
            self.give_back(taken);
            return Ok(());
        };

        // The client size in DIPs: everything below is in DIPs, and the
        // body and the status strip meet at this line.
        let frame_height = pixels.height as f32 * scale;
        let frame_width = pixels.width as f32 * scale;

        // Every fallible call happens BEFORE BeginDraw, so that the draw
        // section below is a straight line with nothing left to fail.
        // The status panes' widths are the one thing not known yet:
        // GetMetrics can return an error, so it runs here, into owned
        // data ([PAIN] #35 - it used to `?` from inside the draw).
        let mut pane_sizes = Vec::with_capacity(self.status_layouts.len());
        for pane in &taken.status_layouts {
            let mut m = DWRITE_TEXT_METRICS::default();
            // SAFETY: out-pointer to an initialized local; pane is live.
            unsafe { pane.GetMetrics(&mut m) }?;
            pane_sizes.push((m.widthIncludingTrailingWhitespace, m.height));
        }
        // Nothing from here to EndDraw may return early. ([PAIN] #12.)
        // SAFETY: target, brushes and layout are live.
        unsafe {
            // Recolor from this frame's theme: the brushes are reused
            // across frames, their colors are not. (The alternative -
            // a brush per color per frame - was the GDI habit, retired.)
            target.header.SetColor(&color(frame.theme.header));

            target.body.SetColor(&color(frame.theme.paper));
            target.marker.SetColor(&color(frame.theme.marker));
            target.ink.SetColor(&color(frame.theme.header_text));
            target.doc_ink.SetColor(&color(frame.theme.ink));
            target.rt.BeginDraw();
            target.rt.Clear(Some(&color(frame.theme.paper)));
            // Every rect below ends at frame_width, never at f32::MAX.
            // [PAIN] #52: a FillRectangle with an infinite edge is CULLED
            // whole on some drivers - the header, the body, the status
            // strip and its rule all drew NOTHING, and no test looked at
            // those strips for two releases. "As wide as the window" is
            // frame_width, which is what the rect means.
            target
                .rt
                .FillRectangle(&band(frame_width, 0.0, header_h), &target.header);
            target.row_ink.SetColor(&color(frame.palette.divider));
            target.rt.FillRectangle(
                &band(frame_width, header_h - 1.0, header_h),
                &target.row_ink,
            );
            // The canvas: everything between the two strips. Defined
            // once - it is the body's fill and, below, its clip.
            let body = band(frame_width, header_h, composer_top);
            target.rt.FillRectangle(&body, &target.body);
            // The transcript column, from the top of the body, in the
            // clip: a long transcript must never paint over the strips.
            // Frames first (behind), then the rows on top of them.
            target
                .rt
                .PushAxisAlignedClip(&body, D2D1_ANTIALIAS_MODE_ALIASED);
            let base_y = header_h + MARGIN - frame.scroll_offset;
            for fr in &taken.frame_rects {
                let fill = frame.palette.frame(fr.fill);
                if fill.3 > 0 {
                    let mut r = fr.rect;
                    r.top += base_y;
                    r.bottom += base_y;
                    let rr = D2D1_ROUNDED_RECT {
                        rect: r,
                        radiusX: 6.0,
                        radiusY: 6.0,
                    };
                    target.fill.SetColor(&color(fill));
                    target.rt.FillRoundedRectangle(&rr, &target.fill);
                    let edge = frame.palette.frame_edge(fr.fill);
                    if edge.3 > 0 {
                        target.row_ink.SetColor(&color(edge));
                        target
                            .rt
                            .DrawRoundedRectangle(&rr, &target.row_ink, 1.0, None);
                    }
                }
            }
            draw_rows(
                target,
                &taken.flat,
                &taken.row_layouts,
                RowsInk {
                    palette: &frame.palette,
                    paper: frame.theme.paper,
                    marker: frame.theme.marker,
                    base_y,
                    cull: Some((body.top, body.bottom)),
                },
            );
            target.rt.PopAxisAlignedClip();
            // The modal, over everything in the body: the body dimmed,
            // then the card, then its rows inside the card's clip.
            if let Some(card) = taken.modal_card {
                target.fill.SetColor(&color(app::scrim(frame.theme.paper)));
                target.rt.FillRectangle(&body, &target.fill);
                target.fill.SetColor(&color(frame.theme.paper));
                target.rt.FillRoundedRectangle(
                    &D2D1_ROUNDED_RECT {
                        rect: card,
                        radiusX: 8.0,
                        radiusY: 8.0,
                    },
                    &target.fill,
                );
                target.row_ink.SetColor(&color(frame.palette.edge));
                target.rt.DrawRoundedRectangle(
                    &D2D1_ROUNDED_RECT {
                        rect: card,
                        radiusX: 8.0,
                        radiusY: 8.0,
                    },
                    &target.row_ink,
                    1.0,
                    None,
                );
                target
                    .rt
                    .PushAxisAlignedClip(&card, D2D1_ANTIALIAS_MODE_ALIASED);
                draw_rows(
                    target,
                    &taken.modal_flat,
                    &taken.modal_text,
                    RowsInk {
                        palette: &frame.palette,
                        paper: frame.theme.paper,
                        marker: frame.theme.marker,
                        base_y: 0.0,
                        cull: None,
                    },
                );
                target.rt.PopAxisAlignedClip();
            }
            target.rt.DrawTextLayout(
                Vector2 {
                    x: MARGIN,
                    y: HEADER_TOP,
                },
                &layout,
                &target.ink,
                D2D1_DRAW_TEXT_OPTIONS_NONE,
            );

            // The canvas: everything between the two strips - the
            // document, and the marker. CLIP: without it a long document
            // paints over the header, and a marker dragged to the edge
            // paints over a strip. Chrome is drawn outside this pair, so
            // nothing in the canvas can ever land on it.
            //
            // The brushes are Target's own, recolored above with the rest
            // - creating one HERE was a `?` inside the clip pair, and an
            // early return between Push and Pop leaves D2D's clip stack
            // unbalanced on top of skipping ValidateRect ([PAIN] #35).
            // The composer: a bordered box in its band above the status
            // strip, the draft in the ink or the placeholder faint. The
            // border is the palette's edge - an input's, as a button's.
            // Chrome, like the strips: outside every clip.
            let composer_band = band(frame_width, composer_top, frame_height - STATUS_HEIGHT);
            target.rt.FillRectangle(&composer_band, &target.body);
            let box_rect = composer_box(frame_width, frame_height, composer_top);
            target.fill.SetColor(&color(frame.palette.edge));
            target.rt.DrawRoundedRectangle(
                &D2D1_ROUNDED_RECT {
                    rect: box_rect,
                    radiusX: 4.0,
                    radiusY: 4.0,
                },
                &target.fill,
                1.0,
                None,
            );
            let clip = D2D_RECT_F {
                top: box_rect.top + COMPOSER_PAD,
                bottom: box_rect.bottom - COMPOSER_PAD,
                ..box_rect
            };
            target
                .rt
                .PushAxisAlignedClip(&clip, D2D1_ANTIALIAS_MODE_ALIASED);
            if let Some(layout) = &taken.composer_layout {
                target.fill.SetColor(&color(if frame.composer_is_draft {
                    frame.palette.ink(app::layout::Style::User)
                } else {
                    frame.palette.ink(app::layout::Style::Note)
                }));
                target.rt.DrawTextLayout(
                    Vector2 {
                        x: box_rect.left + COMPOSER_PAD,
                        y: box_rect.top + COMPOSER_PAD - composer_scroll,
                    },
                    layout,
                    &target.fill,
                    D2D1_DRAW_TEXT_OPTIONS_NONE,
                );
            }
            if let Some(caret) = caret_rect {
                target.rt.FillRectangle(&caret, &target.doc_ink);
            }
            target.rt.PopAxisAlignedClip();

            // The status strip: a rule on top, the header's background
            // (it is chrome, like the header), and the panes laid out
            // left to right with a gap. A pane that would run past the
            // edge is simply not drawn - a status bar never wraps.
            let strip_top = frame_height - STATUS_HEIGHT;
            target
                .rt
                .FillRectangle(&band(frame_width, strip_top, frame_height), &target.header);
            // A quiet one-DIP divider between the composer band and the status strip.
            target.row_ink.SetColor(&color(frame.palette.divider));
            target.rt.FillRectangle(
                &band(frame_width, strip_top, strip_top + 1.0),
                &target.row_ink,
            );
            let mut x = MARGIN;
            for (pane, (pane_w, pane_h)) in taken.status_layouts.iter().zip(&pane_sizes) {
                if x + pane_w > frame_width - MARGIN {
                    break;
                }
                target.rt.DrawTextLayout(
                    Vector2 {
                        x,
                        y: strip_top + (STATUS_HEIGHT - pane_h) / 2.0,
                    },
                    pane,
                    &target.ink,
                    D2D1_DRAW_TEXT_OPTIONS_NONE,
                );
                x += pane_w + MARGIN;
            }

            // Unlike GDI's BeginPaint/EndPaint, BeginDraw/EndDraw do NOT
            // validate the update region. [PAIN] #12: without this, the
            // window repaints forever, about ninety times a second.
            let _ = ValidateRect(Some(hwnd), None);

            // EndDraw flushes the frame and reports device loss.
            if let Err(e) = target.rt.EndDraw(None, None) {
                if e.code() == D2DERR_RECREATE_TARGET {
                    // The device is gone: everything device-dependent is
                    // garbage. Drop it and report; the airlock invalidates
                    // and the next frame rebuilds (see wndproc, WM_PAINT).
                    self.target = None;
                }
                return Err(e);
            }
            // End of the mutable borrow of `target`: the restore below
            // touches `self` again.
            let _ = target;
        }
        self.layout = Some(layout);
        self.give_back(taken);
        Ok(())
    }

    /// Puts the taken vectors back after a draw. Nothing else runs
    /// between take and give_back: the UI thread owns the renderer.
    fn give_back(&mut self, t: Taken) {
        self.flat = t.flat;
        self.row_layouts = t.row_layouts;
        self.row_cache = t.row_cache;
        self.frame_rects = t.frame_rects;
        self.status_layouts = t.status_layouts;
        self.composer_layout = t.composer_layout;
        self.modal_flat = t.modal_flat;
        self.modal_text = t.modal_text;
        self.modal_card = t.modal_card;
        self.modal_rows = t.modal_rows;
    }

    /// The transcript's laid-out height, in DIPs. Zero with no transcript.
    pub(super) fn content_height(&self) -> f32 {
        self.content_height
    }

    /// The viewport the transcript scrolls in, in DIPs, from the window
    /// height of the last layout: the body minus the top margin and the
    /// gap above the status strip.
    pub(super) fn viewport_height(&self) -> f32 {
        (self.composer_top - self.header_height() - 2.0 * MARGIN).max(0.0)
    }

    /// How many frame fills and rows the last layout produced.
    #[cfg(test)]
    pub(super) fn counts(&self) -> (usize, usize) {
        (self.frame_rects.len(), self.flat.len())
    }

    /// A row's rect, by row index, relative to the transcript's top.
    #[cfg(test)]
    pub(super) fn row_rect(&self, i: usize) -> Option<D2D_RECT_F> {
        self.flat.get(i).map(|r| r.rect)
    }

    /// A frame fill's rect, by frame index.
    #[cfg(test)]
    pub(super) fn frame_rect(&self, i: usize) -> Option<(app::layout::Frame, D2D_RECT_F)> {
        self.frame_rects.get(i).map(|f| (f.fill, f.rect))
    }

    /// The action for a click at `at` (DIPs, client coordinates) on the
    /// open modal: the row the drawn rects say was hit, resolved to its
    /// action FROM THE FRAME'S OWN ROW LIST - so what was drawn is what
    /// is clicked, by construction, even if the app's state has moved
    /// on since the paint. None with no modal open, or on nothing.
    pub(super) fn modal_click(&self, at: app::Point) -> Option<app::layout::Action> {
        let card = self.modal_card?;
        // The body behind the card is not the card: a click there is
        // nothing, which lets the floor decide what "outside" means.
        if at.x < card.left || at.x >= card.right || at.y < card.top || at.y >= card.bottom {
            return None;
        }
        let i = modal_hit(&self.modal_flat, at.x, at.y)?;
        match self.modal_rows.get(i)? {
            app::layout::Row::Button { action, .. } | app::layout::Row::Input { action, .. } => {
                Some(action.clone())
            }
            app::layout::Row::Text(..)
            | app::layout::Row::RichText { .. }
            | app::layout::Row::Table { .. } => None,
        }
    }

    /// The drawn rect of the transcript's flat row `i`, in DIPs from
    /// the transcript's top (not the window's); `None` if there is no
    /// such row. The test's and the harness's way to aim a click.
    #[cfg(test)]
    pub(super) fn transcript_row_rect(&self, i: usize) -> Option<D2D_RECT_F> {
        self.flat.get(i).map(|r| r.rect)
    }

    /// The action for a click at `at` (DIPs, client coordinates) on the
    /// transcript, scrolled `scroll` DIPs up: the button or input row
    /// whose drawn rect holds the point, resolved to its action FROM
    /// THE ROWS AS LAID OUT. The rects are from the transcript's top,
    /// which the draw puts at the header plus the margin, less the
    /// scroll - undone here, exactly. The body is the clip the draw
    /// uses: a row scrolled under the header or over the composer is
    /// not on screen, and is not clickable. Text rows, and empty
    /// space, are nothing.
    pub(super) fn transcript_click(
        &self,
        at: app::Point,
        scroll: f32,
    ) -> Option<app::layout::Action> {
        let composer_top = self.composer_top;
        if at.y < self.header_height() || at.y >= composer_top {
            return None;
        }
        let y = at.y + scroll - (self.header_height() + MARGIN);
        let i = modal_hit(&self.flat, at.x, y)?;
        match self.transcript_rows.get(i)? {
            app::layout::Row::Button { action, .. } | app::layout::Row::Input { action, .. } => {
                Some(action.clone())
            }
            app::layout::Row::Text(..)
            | app::layout::Row::RichText { .. }
            | app::layout::Row::Table { .. } => None,
        }
    }

    /// The transcript's rows grouped by block, as last laid out - the
    /// shape `selection::text` reads. Built from `transcript_blocks`,
    /// the row lists the layout kept beside the flat rows.
    pub(super) fn transcript_rows_by_block(&self) -> Vec<Vec<app::layout::Row>> {
        self.transcript_blocks
            .iter()
            .map(|(_, rows)| rows.clone())
            .collect()
    }

    /// The logical position under `at` (DIPs, client coordinates), for
    /// a selection: which block, which of its rows, and which UTF-16
    /// offset in that row's text - DirectWrite's own hit test, so the
    /// answer matches the glyphs it drew. `None` off the transcript,
    /// off a text row, or with nothing laid out.
    pub(super) fn transcript_pos(
        &self,
        at: app::Point,
        scroll: f32,
    ) -> Option<app::selection::Pos> {
        if at.y < self.header_height() || at.y >= self.composer_top {
            return None;
        }
        let y = at.y + scroll - (self.header_height() + MARGIN);
        // The flat row under the point - any kind; the text check follows.
        let i = self.flat.iter().position(|r| {
            at.x >= r.rect.left && at.x < r.rect.right && y >= r.rect.top && y < r.rect.bottom
        })?;
        let flat = self.flat.get(i)?;
        let layout = self.row_layouts.get(flat.text?)?;
        // The block is the one whose rows contain flat row `i`: count
        // the rows of the blocks before it.
        let mut seen = 0usize;
        let mut block = None;
        let mut row_in_block = None;
        for (b, (_, rows)) in self.transcript_blocks.iter().enumerate() {
            let n = rows.len();
            if i < seen + n {
                block = Some(b);
                row_in_block = Some(i - seen);
                break;
            }
            seen += n;
        }
        let (block, row) = (block?, row_in_block?);
        // Hit-test inside the row's layout, in its own coordinates -
        // and in the layout's own origin, which a code block and a
        // quote shift: the same arithmetic the draw uses ([PAIN] #63).
        let (dx, dy) = text_origin(flat.style);
        let (lx, ly) = (at.x - flat.rect.left - dx, y - flat.rect.top - dy);
        let (layout, start, lx, ly) = match layout {
            RowLayout::Text(l) => (l, 0, lx, ly),
            RowLayout::Table(t) => t.hit(lx, ly)?,
        };
        let mut trailing = windows::core::BOOL(0);
        let mut inside = windows::core::BOOL(0);
        let mut metrics = DWRITE_HIT_TEST_METRICS::default();
        // SAFETY: plain COM calls on a live layout; the out-pointers are
        // to locals that outlive the call.
        unsafe { layout.HitTestPoint(lx, ly, &mut trailing, &mut inside, &mut metrics) }.ok()?;
        Some(app::selection::Pos {
            block,
            row,
            utf16: start + metrics.textPosition,
            // The half of the glyph the mouse is on: kept, because the
            // app decides what a press grabs ([PAIN] #63).
            trailing: trailing.as_bool(),
        })
    }

    /// The drawn rect of the transcript's flat row `i`, in PHYSICAL
    /// pixels and CLIENT coordinates - the rect as laid out, put where
    /// the draw puts it (base minus the scroll) - so the harness's
    /// click lands where the row was drawn. `None` if there is no such
    /// row.
    pub(super) fn transcript_row_rect_px(
        &self,
        hwnd: HWND,
        row_i: usize,
    ) -> Option<(i32, i32, i32, i32)> {
        // `BUTTON_BASE + n` asks for the n-th BUTTON row (0-based), by
        // the label the app gave it: the harness cannot name a Row by
        // index honestly - a wrapped text row is several lines in
        // `visible_text` - but it can count buttons.
        let row_i = if row_i >= INPUT_BASE {
            nth_row(&self.transcript_rows, row_i - INPUT_BASE, |r| {
                matches!(r, app::layout::Row::Input { .. })
            })?
        } else if row_i >= BUTTON_BASE {
            nth_row(&self.transcript_rows, row_i - BUTTON_BASE, |r| {
                matches!(r, app::layout::Row::Button { .. })
            })?
        } else {
            row_i
        };
        let r = self.flat.get(self.flat_of_row(row_i)?)?.rect;
        let base = self.header_height() + MARGIN - self.scroll_offset;
        let (dx, dy) = self.dpi(hwnd);
        let sx = dx / 96.0;
        let sy = dy / 96.0;
        Some((
            (r.left * sx).round() as i32,
            ((r.top + base) * sy).round() as i32,
            ((r.right - r.left) * sx).round() as i32,
            ((r.bottom - r.top) * sy).round() as i32,
        ))
    }

    /// The drawn rect of BLOCK `block`'s button labelled `label`, in
    /// physical client pixels - `transcript_row_rect_px` by label, so a
    /// scenario never counts button ordinals. `None` when the block has
    /// no such button (or it is not laid out).
    pub(super) fn button_rect_px(
        &self,
        hwnd: HWND,
        block: usize,
        label: &str,
    ) -> Option<(i32, i32, i32, i32)> {
        // `usize::MAX` for the block means "whichever block has this
        // label" - the question a scenario that does not know (or want to
        // know) the block index is asking.
        let block = if block == usize::MAX {
            app::block_with_button(&self.transcript_blocks, label)?
        } else {
            block
        };
        let row = app::button_row_with_label(&self.transcript_blocks, block, label)?;
        self.transcript_row_rect_px(hwnd, row)
    }

    /// The drawn rect of BLOCK `block`'s first text row, in physical
    /// client pixels - where a drag over a message starts and ends.
    /// `None` when the block has no text or is not laid out.
    pub(super) fn text_row_rect_px(
        &self,
        hwnd: HWND,
        block: usize,
    ) -> Option<(i32, i32, i32, i32)> {
        // `text_row_of` is an index WITHIN the block; the flat rows are
        // one list across every block, so the block's offset is the
        // rows before it. ([PAIN] #60: two index spaces, one number.)
        let in_block = app::text_row_of(&self.transcript_blocks, block)?;
        let offset: usize = self.transcript_blocks[..block]
            .iter()
            .map(|(_, rows)| rows.len())
            .sum();
        let row = offset + in_block;
        let bounds @ (x, y, _, h) = self.transcript_row_rect_px(hwnd, row)?;
        // The row's rect is the whole column; a drag wants the TEXT.
        // DirectWrite's metrics say how wide the glyphs are.
        let flat = self.flat.get(self.flat_of_row(row)?)?;
        let RowLayout::Text(layout) = self.row_layouts.get(flat.text?)? else {
            return Some(bounds);
        };
        let mut metrics = DWRITE_TEXT_METRICS::default();
        // SAFETY: plain COM call on a live layout; out-pointer to a local.
        unsafe { layout.GetMetrics(&mut metrics) }.ok()?;
        let (_, dy) = self.dpi(hwnd);
        let text_w = (metrics.width * dy / 96.0).round() as i32;
        // And the text's LEFT, which a code block and a quote shift
        // inside the row - the same shift the draw applies, so a probe
        // at the answer's left edge is on glyph 0 ([PAIN] #63).
        let (dx, _) = text_origin(flat.style);
        let x = x + (dx * dy / 96.0).round() as i32;
        Some((x, y, text_w, h))
    }

    /// The transcript's scroll offset at the last layout, in DIPs.
    pub(super) fn scrolled_by(&self) -> f32 {
        self.scroll_offset
    }

    /// The composer box as last laid out, in DIPs; `None` before a
    /// layout.
    pub(super) fn composer_rect(&self) -> Option<D2D_RECT_F> {
        self.composer_rect
    }

    /// The header font's line height, as DirectWrite measured it.
    #[cfg(test)]
    pub(super) fn header_line_height(&self) -> f32 {
        self.header_line_h
    }

    /// The header strip's height: its pad, its line, its pad.
    pub(super) fn header_height(&self) -> f32 {
        2.0 * HEADER_TOP + self.header_line_h
    }

    /// The header strip's height in PHYSICAL pixels, for the harness.
    pub(super) fn header_height_px(&self, hwnd: HWND) -> i32 {
        let (_, dy) = self.dpi(hwnd);
        (self.header_height() * dy / 96.0).round() as i32
    }

    /// The header text's layout as last built (the tests ask what it
    /// measured).
    #[cfg(test)]
    pub(super) fn header_layout(&self) -> Option<IDWriteTextLayout> {
        self.layout.clone()
    }

    /// Is `at` (DIPs, client coordinates) inside the composer box that
    /// was drawn? The floor asks, the app decides what "focus" means.
    pub(super) fn composer_click(&self, at: app::Point) -> bool {
        let Some(b) = self.composer_rect else {
            return false;
        };
        at.x >= b.left && at.x < b.right && at.y >= b.top && at.y < b.bottom
    }

    /// The drawn rect of the open modal's row `i`, in PHYSICAL pixels:
    /// the row's DIPs scaled by the renderer's DPI. None with no modal
    /// or no such row. For the harness, so a click lands where the row
    /// was drawn; nothing in the app reads it.
    /// The composer box as laid out, in PHYSICAL pixels: `(x, y, w, h)`.
    pub(super) fn composer_rect_px(&self, hwnd: HWND) -> Option<(i32, i32, i32, i32)> {
        let r = self.composer_rect()?;
        let (dx, dy) = self.dpi(hwnd);
        let sx = dx / 96.0;
        let sy = dy / 96.0;
        Some((
            (r.left * sx).round() as i32,
            (r.top * sy).round() as i32,
            ((r.right - r.left) * sx).round() as i32,
            ((r.bottom - r.top) * sy).round() as i32,
        ))
    }

    pub(super) fn modal_row_rect_px(&self, hwnd: HWND, i: usize) -> Option<(i32, i32, i32, i32)> {
        // usize::MAX asks for the row COUNT, as a 1x1 rect at the origin.
        if i == usize::MAX {
            return Some((self.modal_flat.len() as i32, 1, 1, 1));
        }
        let r = self.modal_flat.get(i)?.rect;
        let (dx, dy) = self.dpi(hwnd);
        let sx = dx / 96.0;
        let sy = dy / 96.0;
        Some((
            (r.left * sx).round() as i32,
            (r.top * sy).round() as i32,
            ((r.right - r.left) * sx).round() as i32,
            ((r.bottom - r.top) * sy).round() as i32,
        ))
    }

    /// Which modal rows carry the keyboard cursor's mark (0 or 1 of
    /// them: the selected row, if any).
    #[cfg(test)]
    pub(super) fn modal_marks(&self) -> Vec<usize> {
        self.modal_flat
            .iter()
            .enumerate()
            .filter(|(_, r)| r.selected)
            .map(|(i, _)| i)
            .collect()
    }

    /// How many rows the last layout gave the modal.
    #[cfg(test)]
    pub(super) fn modal_counts(&self) -> usize {
        self.modal_flat.len()
    }

    /// The modal card's rect, when a modal is open.
    #[cfg(test)]
    pub(super) fn modal_card(&self) -> Option<D2D_RECT_F> {
        self.modal_card
    }

    /// A modal row's rect, by row index.
    #[cfg(test)]
    pub(super) fn modal_row_rect(&self, i: usize) -> Option<D2D_RECT_F> {
        self.modal_flat.get(i).map(|r| r.rect)
    }

    /// Rebuilds the device-dependent half after device loss.
    pub(super) fn recreate(&mut self, hwnd: HWND) -> Result<()> {
        let Some(pixels) = client_px(hwnd)? else {
            return Ok(());
        };
        self.target = None;
        self.create_target(hwnd, pixels)
    }
}

/// Draws laid-out rows: text in its style's ink, buttons and inputs
/// as bordered boxes on the paper. One routine for the transcript and
/// the modal - what they share is the row model. `base_y` is added to
/// every row's top and bottom (the transcript scrolls; the modal does
/// not). Brushes only, nothing created here ([PAIN] #35).
/// How a row list is painted: the palette and the two theme colours
/// the rows need, where the list starts (the transcript scrolls, the
/// modal does not), and the visible band.
struct RowsInk<'a> {
    palette: &'a app::layout::Palette,
    paper: app::Rgba,
    marker: app::Rgba,
    base_y: f32,
    // The visible band, `(top, bottom)` in client DIPs: a row outside
    // it is not submitted at all. The clip alone is not enough -
    // Direct2D processes every `DrawTextLayout` it is given, clipped or
    // not, and a transcript of many 13 KB code blocks spent most of
    // its paint below the viewport ([PAIN] #62). `None` draws all
    // (the modal, whose rows all fit).
    cull: Option<(f32, f32)>,
}

fn draw_rows(target: &mut Target, rows: &[FlatRow], layouts: &[RowLayout], ink: RowsInk<'_>) {
    let RowsInk {
        palette,
        paper,
        marker,
        base_y,
        cull,
    } = ink;
    let m = app::layout::Metrics::default();
    // SAFETY: target and brushes are live, and every layout was built
    // at layout time; nothing here can fail ([PAIN] #35).
    unsafe {
        'rows: for row in rows {
            let mut r = row.rect;
            r.top += base_y;
            r.bottom += base_y;
            if let Some((top, bottom)) = cull
                && (r.bottom <= top || r.top >= bottom)
            {
                continue 'rows;
            }
            // The keyboard cursor: a bar in the theme's marker colour
            // at the row's left edge, before the row itself.
            if row.selected {
                target.fill.SetColor(&color(marker));
                target.rt.FillRectangle(
                    &D2D_RECT_F {
                        left: r.left - 6.0,
                        top: r.top,
                        right: r.left - 2.0,
                        bottom: r.bottom,
                    },
                    &target.fill,
                );
            }
            let ink = palette.ink(row.style);
            match row.kind {
                RowKind::Text => {
                    let mut origin_x = r.left;
                    let mut origin_y = r.top;
                    if matches!(row.style, app::layout::Style::Rule) {
                        let mid = (r.top + r.bottom) / 2.0;
                        target.row_ink.SetColor(&color(palette.edge));
                        target.rt.FillRectangle(
                            &D2D_RECT_F {
                                left: r.left,
                                top: mid - 0.5,
                                right: r.right,
                                bottom: mid + 0.5,
                            },
                            &target.row_ink,
                        );
                        continue;
                    }
                    if matches!(row.style, app::layout::Style::CodeBlock) {
                        target.fill.SetColor(&color(palette.code_bg));
                        target.rt.FillRoundedRectangle(
                            &D2D1_ROUNDED_RECT {
                                rect: r,
                                radiusX: 5.0,
                                radiusY: 5.0,
                            },
                            &target.fill,
                        );
                        target.row_ink.SetColor(&color(palette.edge));
                        target.rt.DrawRoundedRectangle(
                            &D2D1_ROUNDED_RECT {
                                rect: r,
                                radiusX: 5.0,
                                radiusY: 5.0,
                            },
                            &target.row_ink,
                            0.75,
                            None,
                        );
                    } else if matches!(row.style, app::layout::Style::Quote) {
                        target.fill.SetColor(&color(palette.accent));
                        target.rt.FillRectangle(
                            &D2D_RECT_F {
                                left: r.left,
                                top: r.top + 1.0,
                                right: r.left + 3.0,
                                bottom: r.bottom - 1.0,
                            },
                            &target.fill,
                        );
                    }
                    let (dx, dy) = text_origin(row.style);
                    origin_x += dx;
                    origin_y += dy;
                    target.row_ink.SetColor(&color(ink));
                    if let Some(i) = row.text
                        && let Some(l) = layouts.get(i)
                    {
                        match l {
                            RowLayout::Table(t) => {
                                t.draw(target, r, palette, &row.selected_ranges, cull)
                            }
                            RowLayout::Text(l) => draw_text(
                                target,
                                l,
                                origin_x,
                                origin_y,
                                palette.selection,
                                row.selected_ranges.iter().copied(),
                            ),
                        }
                    }
                }
                RowKind::Button => {
                    let rr = D2D1_ROUNDED_RECT {
                        rect: r,
                        radiusX: 4.0,
                        radiusY: 4.0,
                    };
                    target.fill.SetColor(&color(paper));
                    target.rt.FillRoundedRectangle(&rr, &target.fill);
                    target.row_ink.SetColor(&color(palette.edge));
                    target
                        .rt
                        .DrawRoundedRectangle(&rr, &target.row_ink, 1.0, None);
                    if let Some(l) = &row.label {
                        target.row_ink.SetColor(&color(ink));
                        target.rt.DrawTextLayout(
                            // The label centred in the button's height.
                            Vector2 {
                                x: r.left + 8.0,
                                y: r.top + (r.bottom - r.top - m.button_h) / 2.0,
                            },
                            l,
                            &target.row_ink,
                            D2D1_DRAW_TEXT_OPTIONS_NONE,
                        );
                    }
                }
                RowKind::Input => {
                    let rr = D2D1_ROUNDED_RECT {
                        rect: r,
                        radiusX: 4.0,
                        radiusY: 4.0,
                    };
                    target.fill.SetColor(&color(paper));
                    target.rt.FillRoundedRectangle(&rr, &target.fill);
                    target.row_ink.SetColor(&color(palette.edge));
                    target
                        .rt
                        .DrawRoundedRectangle(&rr, &target.row_ink, 1.0, None);
                    if let Some(l) = &row.label {
                        target
                            .rt
                            .PushAxisAlignedClip(&r, D2D1_ANTIALIAS_MODE_ALIASED);
                        target.row_ink.SetColor(&color(ink));
                        target.rt.DrawTextLayout(
                            Vector2 {
                                x: r.left + 8.0,
                                y: r.top + 4.0 - row.input_end.map_or(0.0, |(end, _)| end.y),
                            },
                            l,
                            &target.row_ink,
                            D2D1_DRAW_TEXT_OPTIONS_NONE,
                        );
                        if let Some((end, true)) = row.input_end {
                            let left = (r.left + 8.0 + end.x).min(r.right - 3.0);
                            let caret = D2D_RECT_F {
                                left,
                                right: left + 1.5,
                                top: r.top + 4.0,
                                bottom: r.bottom - 4.0,
                            };
                            target.rt.FillRectangle(&caret, &target.doc_ink);
                        }
                        target.rt.PopAxisAlignedClip();
                    }
                }
            }
        }
    }
}

fn draw_text(
    target: &mut Target,
    l: &IDWriteTextLayout,
    origin_x: f32,
    origin_y: f32,
    selection: Rgba,
    ranges: impl Iterator<Item = (u32, u32)>,
) {
    // SAFETY: live layout, brushes and render target; the hit-test buffer lives through the call.
    unsafe {
        // The selection, behind the glyphs: DirectWrite's
        // own rects for the range - one per line the
        // range spans, so a wrapped selection follows
        // its wrap.

        for (a, z) in ranges {
            target.fill.SetColor(&color(selection));
            // A range spans at most one rect per
            // line; 64 lines is beyond any row here.
            let mut rects = [DWRITE_HIT_TEST_METRICS::default(); 64];
            let mut n = 0u32;
            if l.HitTestTextRange(a, z - a, origin_x, origin_y, Some(&mut rects), &mut n)
                .is_ok()
            {
                for hm in rects.iter().take(n as usize) {
                    target.rt.FillRectangle(
                        &D2D_RECT_F {
                            left: hm.left,
                            top: hm.top,
                            right: hm.left + hm.width,
                            bottom: hm.top + hm.height,
                        },
                        &target.fill,
                    );
                }
            }
        }
        target.rt.DrawTextLayout(
            Vector2 {
                x: origin_x,
                y: origin_y,
            },
            l,
            &target.row_ink,
            D2D1_DRAW_TEXT_OPTIONS_NONE,
        );
    }
}

/// A label layout's width. Layout time only: it is a fallible query.
fn label_width(l: Option<&IDWriteTextLayout>) -> Result<f32> {
    match l {
        Some(l) => {
            let mut metrics = DWRITE_TEXT_METRICS::default();
            // SAFETY: out-pointer to an initialized local; layout is live.
            unsafe { l.GetMetrics(&mut metrics) }?;
            Ok(metrics.widthIncludingTrailingWhitespace)
        }
        None => Ok(0.0),
    }
}

fn make_mono_format(dwrite: &IDWriteFactory, size: f32) -> Result<IDWriteTextFormat> {
    // SAFETY: plain COM call with null-terminated literals.
    unsafe {
        dwrite.CreateTextFormat(
            w!("Consolas"),
            None,
            DWRITE_FONT_WEIGHT_NORMAL,
            DWRITE_FONT_STYLE_NORMAL,
            DWRITE_FONT_STRETCH_NORMAL,
            size,
            w!("en-US"),
        )
    }
}

fn build_styled_layout(
    dwrite: &IDWriteFactory,
    fmt: &IDWriteTextFormat,
    text: &str,
    spans: &[app::markdown::Span],
    style: app::layout::Style,
    max_w: f32,
) -> Result<IDWriteTextLayout> {
    let utf16: Vec<u16> = text.encode_utf16().collect();
    let total_len = utf16.len() as u32;
    // SAFETY: plain DWrite calls on a live factory, format, and layout.
    unsafe {
        let layout = dwrite.CreateTextLayout(&utf16, fmt, max_w, f32::MAX)?;
        if total_len > 0 {
            let full = DWRITE_TEXT_RANGE {
                startPosition: 0,
                length: total_len,
            };
            match style {
                app::layout::Style::Heading(level) => {
                    let size = match level {
                        1 => 20.0,
                        2 => 17.5,
                        3 => 15.5,
                        _ => 14.5,
                    };
                    layout.SetFontSize(size, full)?;
                    layout.SetFontWeight(DWRITE_FONT_WEIGHT_BOLD, full)?;
                }
                app::layout::Style::Quote => {
                    layout.SetFontStyle(DWRITE_FONT_STYLE_ITALIC, full)?;
                }
                _ => {}
            }
            for sp in spans {
                if sp.start >= total_len || sp.len == 0 {
                    continue;
                }
                let len = sp.len.min(total_len - sp.start);
                let range = DWRITE_TEXT_RANGE {
                    startPosition: sp.start,
                    length: len,
                };
                match sp.kind {
                    app::markdown::SpanKind::Bold => {
                        layout.SetFontWeight(DWRITE_FONT_WEIGHT_BOLD, range)?;
                    }
                    app::markdown::SpanKind::Italic => {
                        layout.SetFontStyle(DWRITE_FONT_STYLE_ITALIC, range)?;
                    }
                    app::markdown::SpanKind::BoldItalic => {
                        layout.SetFontWeight(DWRITE_FONT_WEIGHT_SEMI_BOLD, range)?;
                        layout.SetFontStyle(DWRITE_FONT_STYLE_ITALIC, range)?;
                    }
                    app::markdown::SpanKind::Code => {
                        layout.SetFontFamilyName(w!("Consolas"), range)?;
                        layout.SetFontSize(DOC_FONT_SIZE - 1.0, range)?;
                    }
                    app::markdown::SpanKind::Strike => {
                        layout.SetStrikethrough(true, range)?;
                    }
                    app::markdown::SpanKind::Link => {
                        layout.SetUnderline(true, range)?;
                    }
                }
            }
        }
        Ok(layout)
    }
}

fn make_text_format(dwrite: &IDWriteFactory, size: f32) -> Result<IDWriteTextFormat> {
    // SAFETY: plain DWrite call; None = the system font collection.
    unsafe {
        dwrite.CreateTextFormat(
            w!("Segoe UI"),
            None,
            DWRITE_FONT_WEIGHT_NORMAL,
            DWRITE_FONT_STYLE_NORMAL,
            DWRITE_FONT_STRETCH_NORMAL,
            size,
            w!("en-us"),
        )
    }
}

/// The client area in pixels, or None when there is nothing to draw
/// (the window is minimized).
fn client_px(hwnd: HWND) -> Result<Option<D2D_SIZE_U>> {
    let mut rect = RECT::default();
    // SAFETY: out-pointer to an initialized local.
    unsafe { GetClientRect(hwnd, &mut rect)? };
    let (w, h) = (rect.right - rect.left, rect.bottom - rect.top);
    if w <= 0 || h <= 0 {
        return Ok(None);
    }
    Ok(Some(D2D_SIZE_U {
        width: w as u32,
        height: h as u32,
    }))
}

#[cfg(test)]
// Tests unwrap: that is what tests are for.
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    // These run headless: the factories and text layouts need no window.
    // Only the render target does, and it is never created in tests.

    use super::*;
    use windows::Win32::Graphics::DirectWrite::DWRITE_TEXT_METRICS;

    #[test]
    fn the_renderer_starts_without_a_target_or_layout() {
        let r = D2dRenderer::new().expect("D2D and DWrite factories");
        assert!(r.target.is_none());
        assert!(r.layout.is_none());
        // No target and no window: GetDpiForWindow(null) returns 0, which
        // must fall back to 96 rather than become a division by zero.
        assert_eq!(r.dpi(HWND(std::ptr::null_mut())), (96.0, 96.0));
    }

    #[test]
    fn a_layout_is_built_without_a_target() {
        let mut r = D2dRenderer::new().expect("factories");
        let f = Frame::chrome("hello", vec![], app::LIGHT);
        r.layout(&f, 300.0, 300.0).expect("layout");
        assert!(r.layout.is_some());
    }

    /// The upgrade hook, demonstrated: geometry off the retained layout,
    /// no window in sight. This is how a caret or a scrollbar gets built.
    #[test]
    fn the_retained_layout_reports_its_geometry() {
        let mut r = D2dRenderer::new().expect("factories");
        let f = Frame::chrome("the quick brown fox", vec![], app::LIGHT);
        r.layout(&f, 120.0, 300.0).expect("layout"); // narrow enough to wrap
        let layout = r.layout.as_ref().unwrap();
        let mut metrics = DWRITE_TEXT_METRICS::default();
        // SAFETY: out-pointer to an initialized local.
        let _ = unsafe { layout.GetMetrics(&mut metrics) };
        assert!(metrics.width > 0.0);
        assert!(
            metrics.height > HEADER_FONT_SIZE,
            "wrapped to more than one line"
        );
    }
}

#[cfg(test)]
// Tests unwrap and expect: that is what tests are for.
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod transcript_tests {
    use super::*;
    use crate::app::layout::{Action, Row, Style};

    fn block(frame: app::layout::Frame, rows: Vec<Row>) -> BlockFrame {
        BlockFrame { frame, rows }
    }

    fn frame_with(blocks: Vec<BlockFrame>) -> Frame {
        let mut f = Frame::chrome("h", vec![], app::DARK);
        f.transcript = blocks;
        f
    }

    /// A click in a code block lands on the glyph under the mouse.
    /// The draw shifts a code block's text by its padding; the hit test
    /// used to forget that, so every probe `padding` px wide at the
    /// start of the block - the first character - hit the SECOND one
    /// ([PAIN] #63). The probe is in the draw's own coordinates: the
    /// layout's answer for where glyph 0 starts, plus the shift the
    /// draw applies, plus half a glyph.
    #[test]
    fn a_click_in_a_code_block_hits_the_glyph_under_the_mouse() {
        let mut r = D2dRenderer::new().expect("factories");
        let f = frame_with(vec![block(
            app::layout::Frame::None,
            vec![Row::Text("abcdef".into(), Style::CodeBlock)],
        )]);
        r.layout(&f, 400.0, 600.0).expect("layout");
        let (dx, dy) = text_origin(Style::CodeBlock);
        for (utf16, want) in [(0u32, 0usize), (5, 5)] {
            let (mut x, mut y) = (0.0, 0.0);
            let mut hit = DWRITE_HIT_TEST_METRICS::default();
            // SAFETY: out-pointers to locals; the layout is live.
            unsafe {
                r.row_layouts[0]
                    .text()
                    .unwrap()
                    .HitTestTextPosition(utf16, false, &mut x, &mut y, &mut hit)
            }
            .expect("hit test");
            let rect = r.flat[0].rect;
            // The probe in CLIENT coordinates, where a click arrives:
            // the row's rect is in transcript coordinates, below the
            // header, as `transcript_pos` itself undoes.
            let (base_x, base_y) = (0.0, r.header_height() + MARGIN);
            let at = app::Point {
                x: base_x + rect.left + dx + x + hit.width / 2.0,
                y: base_y + rect.top + dy + y + hit.height / 2.0,
            };
            let pos = r
                .transcript_pos(at, 0.0)
                .expect("the probe is inside the row");
            assert_eq!(
                pos.utf16, want as u32,
                "a probe at the centre of glyph {want} hit glyph {}: the hit test's origin must be the draw's",
                pos.utf16
            );
        }
    }

    #[test]
    fn an_open_modal_is_laid_out_on_a_card_that_fits_the_body() {
        let mut r = D2dRenderer::new().expect("factories");
        let mut f = frame_with(vec![]);
        f.modal = vec![
            Row::Text("Help".into(), Style::Response),
            Row::Text(
                "Enter sends, Shift+Enter is a newline.".into(),
                Style::Response,
            ),
            Row::Button {
                label: "Close".into(),
                action: Action::CloseModal,
            },
        ];
        r.layout(&f, 400.0, 600.0).expect("layout");
        assert_eq!(r.modal_counts(), 3, "the modal's rows are laid out");
        let card = r.modal_card().expect("a card");
        for i in 0..3 {
            let rr = r.modal_row_rect(i).expect("row");
            assert!(
                rr.top >= card.top && rr.bottom <= card.bottom,
                "row {i} inside the card: {rr:?} vs {card:?}"
            );
        }
        let body_top = r.header_height();
        let body_bottom = 600.0 - STATUS_HEIGHT - COMPOSER_HEIGHT;
        assert!(
            card.top >= body_top && card.bottom <= body_bottom,
            "the card stays inside the body: {card:?}"
        );
        assert!(
            card.left >= MARGIN && card.right <= 400.0 - MARGIN,
            "the card keeps the page margin: {card:?}"
        );
        // On a wide window the card is a panel, centred and inset -
        // not a column that happens to have a border.
        let mut f = frame_with(vec![]);
        f.modal = vec![Row::Text("Help".into(), Style::Response)];
        r.layout(&f, 1000.0, 600.0).expect("layout");
        let card = r.modal_card().expect("a card");
        assert!(
            card.left > MARGIN && card.right < 1000.0 - MARGIN,
            "inset on a wide window: {card:?}"
        );
        let cx = (card.left + card.right) / 2.0;
        assert!((cx - 500.0).abs() < 1.0, "centred: {card:?}");
        assert!(
            card.right - card.left <= 560.0 + 0.5,
            "never wider than the cap: {card:?}"
        );
    }

    #[test]
    fn a_tall_modal_card_is_clipped_to_the_body_and_no_modal_means_no_card() {
        let mut r = D2dRenderer::new().expect("factories");
        let mut f = frame_with(vec![]);
        f.modal = (0..60)
            .map(|i| Row::Text(format!("line {i}"), Style::Response))
            .collect();
        r.layout(&f, 400.0, 600.0).expect("layout");
        let card = r.modal_card().expect("a card");
        let body_bottom = 600.0 - STATUS_HEIGHT - COMPOSER_HEIGHT;
        assert!(
            card.bottom <= body_bottom && card.top >= r.header_height(),
            "a tall card never paints over a strip: {card:?}"
        );
        let f = frame_with(vec![]);
        r.layout(&f, 400.0, 600.0).expect("layout");
        assert_eq!(r.modal_card(), None, "no modal, no card");
        assert_eq!(r.modal_counts(), 0);
    }

    #[test]
    fn a_click_on_a_modal_button_finds_its_row_and_nothing_else_does() {
        let rect = |l: f32, t: f32, r: f32, b: f32| D2D_RECT_F {
            left: l,
            top: t,
            right: r,
            bottom: b,
        };
        let rows = vec![
            FlatRow {
                input_end: None,
                rect: rect(10.0, 10.0, 300.0, 26.0),
                kind: RowKind::Text,
                style: Style::Response,
                text: Some(0),
                label: None,
                selected: false,
                selected_ranges: Vec::new(),
                row: 0,
            },
            FlatRow {
                input_end: None,
                rect: rect(10.0, 30.0, 80.0, 54.0),
                kind: RowKind::Button,
                style: Style::Button,
                text: None,
                label: None,
                selected: false,
                selected_ranges: Vec::new(),
                row: 0,
            },
            FlatRow {
                input_end: None,
                rect: rect(88.0, 30.0, 150.0, 54.0),
                kind: RowKind::Button,
                style: Style::Button,
                text: None,
                label: None,
                selected: false,
                selected_ranges: Vec::new(),
                row: 0,
            },
            FlatRow {
                input_end: None,
                rect: rect(10.0, 60.0, 300.0, 84.0),
                kind: RowKind::Input,
                style: Style::Button,
                text: None,
                label: None,
                selected: false,
                selected_ranges: Vec::new(),
                row: 0,
            },
        ];
        // Inside each button, by its own rect.
        assert_eq!(modal_hit(&rows, 40.0, 42.0), Some(1), "the first button");
        assert_eq!(modal_hit(&rows, 120.0, 42.0), Some(2), "the second");
        // The gap between two buttons on one line is nobody's.
        assert_eq!(
            modal_hit(&rows, 84.0, 42.0),
            None,
            "the gap between buttons"
        );
        // Text is not clickable, even inside its rect.
        assert_eq!(modal_hit(&rows, 100.0, 18.0), None, "a text row");
        // An input IS clickable: it takes the keyboard.
        assert_eq!(modal_hit(&rows, 100.0, 72.0), Some(3), "the input");
        // Edges: left/top inclusive, right/bottom exclusive.
        assert_eq!(
            modal_hit(&rows, 10.0, 30.0),
            Some(1),
            "the top-left corner is inside"
        );
        assert_eq!(
            modal_hit(&rows, 80.0, 42.0),
            None,
            "the right edge is outside"
        );
        assert_eq!(
            modal_hit(&rows, 40.0, 54.0),
            None,
            "the bottom edge is outside"
        );
    }

    #[test]
    fn a_click_resolves_to_the_action_of_the_row_that_was_drawn() {
        let mut r = D2dRenderer::new().expect("factories");
        let mut f = frame_with(vec![]);
        f.modal = vec![
            Row::Text("Stats".into(), Style::Response),
            Row::Button {
                label: "Compact".into(),
                action: Action::Compact,
            },
            Row::Button {
                label: "Close".into(),
                action: Action::CloseModal,
            },
        ];
        r.layout(&f, 400.0, 600.0).expect("layout");
        let close = r.modal_row_rect(2).expect("the Close row");
        let compact = r.modal_row_rect(1).expect("the Compact row");
        let at = |rr: D2D_RECT_F| app::Point {
            x: (rr.left + rr.right) / 2.0,
            y: (rr.top + rr.bottom) / 2.0,
        };
        assert_eq!(
            r.modal_click(at(close)),
            Some(Action::CloseModal),
            "the Close button, by its drawn rect"
        );
        assert_eq!(r.modal_click(at(compact)), Some(Action::Compact));
        // On the text row, and outside the card: nothing.
        assert_eq!(r.modal_click(app::Point { x: 2.0, y: 2.0 }), None);
        // With no modal open: nothing, whatever the point.
        let f = frame_with(vec![]);
        r.layout(&f, 400.0, 600.0).expect("layout");
        assert_eq!(r.modal_click(at(close)), None, "no modal, no click");
    }

    /// The transcript knows where its rows were drawn, too: a click on
    /// a button row (an approval's Approve, say) resolves to THAT row's
    /// Action - from the list the rows were built from, as the modal's
    /// does - and the scroll offset is added back, since the rects are
    /// from the transcript's top and the click is from the window's. A
    /// click on text, or below the last row, is nothing.
    #[test]
    fn a_click_on_a_transcript_button_resolves_to_its_action_and_respects_the_scroll() {
        let mut r = D2dRenderer::new().expect("factories");
        let mut block = BlockFrame {
            frame: app::layout::Frame::None,
            rows: vec![
                Row::Text("Allow read_file?".into(), Style::Response),
                Row::Button {
                    label: "Approve".into(),
                    action: Action::Approve(0),
                },
                Row::Button {
                    label: "Deny".into(),
                    action: Action::Deny(0),
                },
            ],
        };
        block.frame = app::layout::Frame::Approval;
        let f = frame_with(vec![block]);
        r.layout(&f, 400.0, 600.0).expect("layout");
        // Row 1 is Approve, row 2 is Deny, in the flat list.
        let approve = r.transcript_row_rect(1).expect("the Approve row");
        let deny = r.transcript_row_rect(2).expect("the Deny row");
        assert!(deny.left > approve.left, "Deny is right of Approve");
        let at = |rr: D2D_RECT_F, dy: f32| app::Point {
            x: (rr.left + rr.right) / 2.0,
            y: (rr.top + rr.bottom) / 2.0 + dy,
        };
        // Not scrolled: the rects are from the transcript's top, which
        // sits MARGIN below the header - where the draw puts it.
        let base = r.header_height() + MARGIN;
        assert_eq!(
            r.transcript_click(at(approve, base), 0.0),
            Some(Action::Approve(0))
        );
        assert_eq!(
            r.transcript_click(at(deny, base), 0.0),
            Some(Action::Deny(0))
        );
        // The text row above the buttons: nothing.
        let text = r.transcript_row_rect(0).expect("the text row");
        assert_eq!(r.transcript_click(at(text, base), 0.0), None);
        // Scrolled down by 20: the rows have moved UP by 20 on screen,
        // so the same screen point is no longer on Approve, and the
        // point 20 higher is.
        assert_eq!(r.transcript_click(at(approve, base), 20.0), None);
        assert_eq!(
            r.transcript_click(at(approve, base - 20.0), 20.0),
            Some(Action::Approve(0))
        );
        // Far below the last row: nothing.
        assert_eq!(
            r.transcript_click(app::Point { x: 200.0, y: 550.0 }, 0.0),
            None
        );
        // Scrolled so that a row sits UNDER the header: the clip hides
        // it, and a click there must not reach it. The text row is 0,
        // at the transcript's top; with a scroll that puts its middle
        // above the body, a point there is a point on the header.
        let text = r.transcript_row_rect(0).expect("the text row");
        // The draw puts rect y on screen at y - scroll + HEADER + MARGIN;
        // so to put a rect's middle at screen Y, scroll = mid + HEADER
        // + MARGIN - Y.
        let text_mid = (text.top + text.bottom) / 2.0;
        let scroll = text_mid + r.header_height() + MARGIN - (r.header_height() - 10.0);
        let in_header = app::Point {
            x: (text.left + text.right) / 2.0,
            y: r.header_height() - 10.0,
        };
        // Its rect, mapped, IS under that point - so only the clip can
        // say no. (Text is nothing anyway; the buttons are what a
        // header-hidden row could steal, so check the row after too.)
        assert_eq!(r.transcript_click(in_header, scroll), None);
        let approve = r.transcript_row_rect(1).expect("the Approve row");
        let a_mid = (approve.top + approve.bottom) / 2.0;
        let scroll = a_mid + r.header_height() + MARGIN - (r.header_height() - 10.0);
        let in_header = app::Point {
            x: (approve.left + approve.right) / 2.0,
            y: r.header_height() - 10.0,
        };
        assert_eq!(
            r.transcript_click(in_header, scroll),
            None,
            "an Approve scrolled under the header is not clickable"
        );
    }

    /// The header strip is exactly as tall as its text needs: the top
    /// pad, the header font's line height, the top pad again. Not a
    /// magic number that once left 22 DIPs of dead space under one line,
    /// and not so tight that the text layout clips. The text is
    /// measured by DirectWrite, so the strip is a function of the font.
    #[test]
    fn the_header_strip_is_its_text_height_plus_its_pads() {
        let mut r = D2dRenderer::new().expect("factories");
        let f = frame_with(vec![]);
        r.layout(&f, 400.0, 600.0).expect("layout");
        let text_h = r.header_line_height();
        assert!(text_h > 0.0, "the header font measured: {text_h}");
        let want = 2.0 * HEADER_TOP + text_h;
        assert_eq!(r.header_height(), want);
        // And a real strip: taller than the text, shorter than the old 60.
        assert!(r.header_height() > text_h);
        assert!(
            r.header_height() < 60.0,
            "the old height, with its dead space"
        );
        // The header text's layout is NOT clipped by the strip: its
        // box is at least the text's height.
        let layout = r.header_layout().expect("a header layout");
        let mut m = DWRITE_TEXT_METRICS::default();
        // SAFETY: out-pointer to an initialized local; layout is live.
        unsafe { layout.GetMetrics(&mut m) }.expect("metrics");
        assert!(
            m.height <= r.header_height(),
            "the text ({}) fits the strip ({})",
            m.height,
            r.header_height()
        );
    }

    #[test]
    fn multiline_composer_grows_upward_and_reserves_transcript_space() {
        let mut r = D2dRenderer::new().expect("factories");
        let mut f = frame_with(vec![]);
        r.layout(&f, 400.0, 600.0).expect("layout");
        let compact = r.composer_rect().unwrap();
        let viewport = r.viewport_height();
        f.composer_is_draft = true;
        f.composer = "first\nsecond\n".encode_utf16().collect();
        r.layout(&f, 400.0, 600.0).expect("layout");
        let expanded = r.composer_rect().unwrap();
        assert!(expanded.top < compact.top);
        assert_eq!(expanded.bottom, compact.bottom);
        assert_eq!(viewport - r.viewport_height(), compact.top - expanded.top);
        f.composer = "wrapped words ".repeat(200).encode_utf16().collect();
        r.layout(&f, 400.0, 600.0).expect("layout");
        let capped = r.composer_rect().unwrap();
        assert!(capped.top < expanded.top && capped.bottom - capped.top <= 200.0);
        f.composer_caret_utf16 = f.composer.len() as u32;
        r.layout(&f, 400.0, 600.0).expect("last line");
        assert!(r.composer_scroll > 0.0);
        assert!(r.caret_rect.bottom <= capped.bottom);
        f.composer_caret_utf16 = 0;
        r.layout(&f, 400.0, 600.0).expect("first line");
        assert_eq!(r.composer_scroll, 0.0);
    }

    /// The composer box knows where it was drawn: a click inside it is
    /// the composer's (the app focuses it), a click anywhere else is
    /// not. The renderer answers "in or out" from the rect it drew;
    /// which is what it does for a modal's rows.
    #[test]
    fn a_click_inside_the_composer_box_is_the_composers_and_outside_is_not() {
        let mut r = D2dRenderer::new().expect("factories");
        let f = frame_with(vec![]);
        r.layout(&f, 400.0, 600.0).expect("layout");
        let b = r.composer_rect().expect("the box was drawn");
        assert!(b.bottom > b.top && b.right > b.left, "{b:?}");
        let inside = app::Point {
            x: (b.left + b.right) / 2.0,
            y: (b.top + b.bottom) / 2.0,
        };
        assert!(r.composer_click(inside), "the middle of the box");
        // Above the box (the transcript), below it (the status strip),
        // and far outside: not the composer's.
        for p in [
            app::Point {
                x: inside.x,
                y: b.top - 1.0,
            },
            app::Point {
                x: inside.x,
                y: b.bottom + 1.0,
            },
            app::Point { x: -50.0, y: -50.0 },
        ] {
            assert!(!r.composer_click(p), "{p:?} is outside the box {b:?}");
        }
    }

    /// The card bounds the click, not just the rows: with a row rect
    /// that (by a layout bug) sticks out past the card, a click on the
    /// part outside the card is nothing. Real geometry never overlaps
    /// like this - which is why the first version of this test could not
    /// see the guard: its "outside" point was outside every row too.
    #[test]
    fn a_click_outside_the_card_is_nothing_even_on_a_row_rect() {
        let mut r = D2dRenderer::new().expect("factories");
        let mut f = frame_with(vec![]);
        f.modal = vec![Row::Button {
            label: "Close".into(),
            action: Action::CloseModal,
        }];
        r.layout(&f, 400.0, 600.0).expect("layout");
        // Move the drawn row 200 DIPs left of the card, and make the
        // click land on it there.
        r.modal_flat[0].rect.left -= 200.0;
        r.modal_flat[0].rect.right -= 200.0;
        let rr = r.modal_flat[0].rect;
        let at = app::Point {
            x: (rr.left + rr.right) / 2.0,
            y: (rr.top + rr.bottom) / 2.0,
        };
        assert!(
            at.x < r.modal_card().expect("card").left,
            "the point is off the card: {at:?}"
        );
        assert_eq!(r.modal_click(at), None, "outside the card, nothing");
    }

    /// The keyboard cursor is VISIBLE: the selected modal row is
    /// marked - a filled bar behind it in the palette's selection ink -
    /// and only that row. Without this the keyboard is blind.
    /// A panel taller than the body keeps its BUTTONS in view: the text
    /// that does not fit is clipped (the card's clip does that), but the
    /// trailing button rows - Close, always - are placed at the card's
    /// bottom, never below it. Found by the keyboard e2e: Context's four
    /// buttons sat at y=1083 on an 888-pixel window, unreachable by mouse
    /// or Tab, and only Escape could close it.
    #[test]
    fn a_tall_panel_keeps_its_trailing_buttons_inside_the_card() {
        let mut r = D2dRenderer::new().expect("factories");
        let mut f = frame_with(vec![]);
        let mut rows: Vec<Row> = (0..60)
            .map(|i| Row::Text(format!("line {i}"), Style::Response))
            .collect();
        for label in ["Compact", "Clear", "New Session", "Close"] {
            rows.push(Row::Button {
                label: label.into(),
                action: Action::CloseModal,
            });
        }
        f.modal = rows;
        r.layout(&f, 400.0, 600.0).expect("layout");
        let card = r.modal_card().expect("a card");
        let n = r.modal_counts();
        assert_eq!(n, 64);
        // The four buttons share one line at the card's bottom, inside it.
        let b0 = r.modal_row_rect(n - 4).expect("button");
        let b3 = r.modal_row_rect(n - 1).expect("Close");
        assert_eq!(b0.top, b3.top, "the trailing buttons share a line");
        assert!(
            b3.bottom <= card.bottom + 0.01,
            "Close inside the card: {b3:?} vs {card:?}"
        );
        assert!(b0.top >= card.top, "and below the card's top");
        // The text rows run from the card's top downward and are clipped
        // by the card - some of them past its bottom, which is the draw's
        // clip's job, not the layout's.
        let t0 = r.modal_row_rect(0).expect("text");
        assert!(t0.top >= card.top);
    }

    #[test]
    fn the_selected_modal_row_is_marked_and_no_other_is() {
        let mut r = D2dRenderer::new().expect("factories");
        let mut f = frame_with(vec![]);
        f.modal = vec![
            Row::Text("Context".into(), Style::Response),
            Row::Button {
                label: "Compact".into(),
                action: Action::Compact,
            },
            Row::Button {
                label: "Clear".into(),
                action: Action::Clear,
            },
        ];
        f.modal_sel = Some(2);
        r.layout(&f, 400.0, 600.0).expect("layout");
        let marks = r.modal_marks();
        assert_eq!(marks, vec![2], "exactly the selected row is marked");
        f.modal_sel = None;
        r.layout(&f, 400.0, 600.0).expect("layout");
        assert!(r.modal_marks().is_empty(), "no cursor, no marks");
    }

    #[test]
    fn a_transcript_lays_out_its_rows_in_order_and_tallies_its_height() {
        let mut r = D2dRenderer::new().expect("factories");
        let f = frame_with(vec![
            block(
                app::layout::Frame::User,
                vec![Row::Text("hello".into(), Style::User)],
            ),
            block(
                app::layout::Frame::None,
                vec![Row::Text("✓ compacted".into(), Style::Info)],
            ),
        ]);
        r.layout(&f, 400.0, 600.0).expect("layout");
        let (frames, rows) = r.counts();
        assert_eq!((frames, rows), (1, 2), "one framed block, two text rows");
        let user = r.frame_rect(0).unwrap().1;
        let first = r.row_rect(0).unwrap();
        let second = r.row_rect(1).unwrap();
        assert!(
            user.top < first.top && user.bottom > first.bottom,
            "the frame surrounds its row: frame {user:?} row {first:?}"
        );
        assert!(
            second.top > first.bottom,
            "info comes after the user block: {first:?} {second:?}"
        );
        assert!(r.content_height() > 0.0);
        assert_eq!(
            first.right - first.left,
            400.0 - 2.0 * MARGIN - 2.0 * app::layout::Metrics::default().padding,
            "text width is the column minus the frame's padding"
        );
    }

    #[test]
    fn redirect_caret_tracks_the_draft_not_the_hint() {
        let mut r = D2dRenderer::new().expect("factories");
        let input = |draft: &str| Row::Input {
            draft: draft.into(),
            hint: "instructions".into(),
            action: Action::FocusRedirect(2),
        };
        let mut f = frame_with(vec![block(app::layout::Frame::Approval, vec![input("")])]);
        f.redirect_caret = Some(2);
        r.layout(&f, 400.0, 600.0).unwrap();
        let (start, visible) = r.flat[0].input_end.unwrap();
        assert!(visible && start.x == 0.0);
        f.transcript[0].rows[0] = input("first\nsecond ");
        r.layout(&f, 400.0, 600.0).unwrap();
        let (end, visible) = r.flat[0].input_end.unwrap();
        assert!(visible && end.x > 0.0 && end.y > 0.0);
        f.redirect_caret = None;
        r.layout(&f, 400.0, 600.0).unwrap();
        let (hidden, visible) = r.flat[0].input_end.unwrap();
        assert!(!visible && hidden.y == end.y);
    }

    #[test]
    fn a_button_is_as_wide_as_its_label_and_two_buttons_share_a_line() {
        let mut r = D2dRenderer::new().expect("factories");
        let f = frame_with(vec![block(
            app::layout::Frame::Approval,
            vec![
                Row::Text("bash ls (high)".into(), Style::Tool),
                Row::Button {
                    label: "Approve".into(),
                    action: Action::Approve(0),
                },
                Row::Button {
                    label: "Deny".into(),
                    action: Action::Deny(0),
                },
                Row::Input {
                    draft: "use tabs".into(),
                    action: Action::Redirect(0),
                    hint: String::new(),
                },
            ],
        )]);
        r.layout(&f, 400.0, 600.0).expect("layout");
        let (_, rows) = r.counts();
        assert_eq!(rows, 4);
        let approve = r.row_rect(1).unwrap();
        let deny = r.row_rect(2).unwrap();
        let input = r.row_rect(3).unwrap();
        assert!(
            approve.right - approve.left < 120.0,
            "a button hugs its label: {approve:?}"
        );
        assert_eq!(approve.top, deny.top, "the two buttons share a line");
        assert!(
            deny.left > approve.right,
            "deny is to the right of approve: {approve:?} {deny:?}"
        );
        assert!(
            input.top >= approve.bottom,
            "the input is below the buttons"
        );
        assert!(
            input.right - input.left > approve.right - approve.left,
            "the input spans the column"
        );
    }

    #[test]
    fn table_hits_use_tsv_offsets_and_narrow_columns_wrap() {
        let mut r = D2dRenderer::new().unwrap();
        let (_, rows) = app::layout::block_rows(0, &app::block::ChatBlock::Response {
            text: "| \u{1f600} | Right |\n| :---: | ---: |\n| a | **b** |\n| c | a much longer string of words for wrapping |".into(),
            expanded: true,
        }, None);
        let f = frame_with(vec![block(app::layout::Frame::None, rows)]);
        r.layout(&f, 640.0, 600.0).unwrap();
        assert_eq!(r.flat.len(), 1);
        let rect = r.flat[0].rect;
        let height = rect.bottom - rect.top;
        let hit = |x| {
            r.transcript_pos(
                app::Point {
                    x,
                    y: r.header_height() + MARGIN + rect.top + height / 2.0,
                },
                0.0,
            )
            .unwrap()
        };
        assert_eq!(hit(rect.left + 75.0).utf16, 9, "centered first column");
        assert_eq!(hit(rect.left + 1.0).utf16, 9);
        assert_eq!(hit(rect.right - 1.0).release_edge(false), 12);
        r.layout(&f, 190.0, 600.0).unwrap();
        let narrow = r.flat[0].rect;
        assert!(narrow.bottom - narrow.top > height);
    }

    #[test]
    fn markdown_response_builds_styled_dwrite_layouts_and_measures_code_and_rule() {
        let mut r = D2dRenderer::new().unwrap();
        let (_, md_rows) = app::layout::block_rows(
            0,
            &app::block::ChatBlock::Response {
                text: "# Title

Hello **bold** `code`

```rust
let x = 1;
```

---"
                .into(),
                expanded: true,
            },
            None,
        );
        let f = frame_with(vec![block(app::layout::Frame::None, md_rows)]);
        r.layout(&f, 640.0, 480.0).unwrap();
        // Title, paragraph, lang label, code block, rule = 5 rows.
        assert_eq!(r.counts().1, 5);
        let rule_rect = r.row_rect(4).unwrap();
        assert!((rule_rect.bottom - rule_rect.top - 10.0).abs() < 0.01);
        let code_rect = r.row_rect(3).unwrap();
        assert!(code_rect.bottom - code_rect.top > 20.0);
        // Verify bold span actually reached DirectWrite on the paragraph row.
        let mut weight = windows::Win32::Graphics::DirectWrite::DWRITE_FONT_WEIGHT_NORMAL;
        // SAFETY: out-pointer to an initialized local; layout is live.
        unsafe {
            r.row_layouts[1]
                .text()
                .unwrap()
                .GetFontWeight(6, &mut weight, None)
                .unwrap();
        }
        assert_eq!(
            weight,
            windows::Win32::Graphics::DirectWrite::DWRITE_FONT_WEIGHT_BOLD
        );
    }
}

/// Where a text row's glyphs start, relative to its rect: the one
/// arithmetic the draw and the hit test share. They MUST agree - the
/// hit test used to forget the insets, so a click in a code block or a
/// quote landed `padding` or `12` px to the right of the glyph under
/// the mouse, and the first character of every code block could never
/// be the start of a selection ([PAIN] #63).
#[must_use]
fn text_origin(style: app::layout::Style) -> (f32, f32) {
    let m = app::layout::Metrics::default();
    match style {
        app::layout::Style::CodeBlock => (m.padding, m.padding),
        app::layout::Style::Quote => (12.0, 0.0),
        _ => (0.0, 0.0),
    }
}
